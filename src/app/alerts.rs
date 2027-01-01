//! What rings when something goes down or is up again: Uptime Kuma's own word, a push to each device
//! that wants to hear it.
//!
//! Spec: ARCHITECTURE.md § The app (Alerts). Uptime Kuma watches and keeps what it saw; moi reads what
//! is new in its database every few seconds, which costs one look at a counter while nothing changed.
//! What is muted, what the user stopped, and what is still starting after a boot does not ring; what is
//! still down ten minutes after a boot rings once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;

use super::push::{Push, send};
use super::state::QUIET;
use super::{apps, devices, phones};
use crate::docker::Docker;
use crate::mcp::app::{Cx, hostname};
use crate::state::StateDir;
use crate::state::db::Db;

/// How often what is new is looked for.
pub const EVERY: Duration = Duration::from_secs(3);
/// The last of Uptime Kuma's records that was read (`moi.db`).
const SEEN: &str = "app.alerts_seen";
/// The boot after which what did not come back was told (`moi.db`).
const TOLD: &str = "app.alerts_boot";

/// A change of a monitor that Uptime Kuma wrote down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub id: i64,
    pub monitor: i64,
    pub name: String,
    pub up: bool,
    pub message: String,
    pub at: i64,
    /// When it went down, where it is up again.
    pub down_since: Option<i64>,
}

/// What watches: the database it reads, and how it was when it was read last.
#[derive(Debug, Default)]
pub struct Watch {
    db: Option<(PathBuf, Connection, i64)>,
    looked_for: Option<std::time::Instant>,
    /// The last record that was read, with news in it or not.
    read: i64,
}

impl Watch {
    /// Uptime Kuma's database, opened once; looked for again after a while where there is none.
    fn open(&mut self, cx: &Cx, config: &crate::config::Config) -> Option<&mut (PathBuf, Connection, i64)> {
        let gone = self.db.as_ref().is_some_and(|(path, ..)| !path.exists());
        if gone {
            self.db = None;
        }
        if self.db.is_none() && self.looked_for.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
            self.looked_for = Some(std::time::Instant::now());
            let docker = Docker::new(Arc::clone(&cx.host)).with_timeout(Duration::from_secs(5));
            let kuma = crate::monitors::local_inventory(cx.host.as_ref(), config, &docker).ok()?;
            let path = cx.host.real_path(Path::new(&kuma.db)).ok()?;
            let conn = crate::monitors::inventory::open_read_only(&path)?;
            self.db = Some((path, conn, -1));
        }
        self.db.as_mut()
    }

    /// One look: what changed since the last one rings.
    pub fn look(&mut self, cx: &Cx) {
        let Ok(loaded) = crate::config::load(cx.host.as_ref(), &cx.paths) else { return };
        let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
        let Ok(db) = state.open_db(cx.host.as_ref()) else { return };
        let nobody = devices::all(&db).is_empty() && !phones::rings(&db);
        if !loaded.config.monitors.kuma.enabled || nobody {
            return;
        }
        let Some(name) = hostname(&loaded) else { return };
        let origin = cx.origin.clone().unwrap_or_else(|| format!("https://{name}"));
        let read = self.read;
        let Some((_, conn, version)) = self.open(cx, &loaded.config) else { return };
        let up = cx.host.read_to_string(Path::new("/proc/uptime")).ok();
        let up = up.and_then(|t| t.split('.').next()?.parse::<i64>().ok()).unwrap_or(QUIET);
        let now = crate::host::unix_seconds(cx.host.now());
        // the counter moves with every write of another program: the same number, nothing new
        let counter: i64 = conn.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap_or(0);
        let boot = (now - up) / 120;
        let told = db.setting(TOLD).and_then(|t| t.parse::<i64>().ok());
        let owes = (QUIET..QUIET + 3600).contains(&up) && told.is_none_or(|t| (t - boot).abs() > 1);
        if counter == *version && !owes {
            return;
        }
        *version = counter;
        let ring = |push: &Push| {
            phones::ring(&cx.host, &loaded.config, &db, &origin, push, 0);
            send(&cx.host, &db, &origin, push, true, 0);
        };
        let list = || apps::list(&cx.host, &loaded, &db).unwrap_or_default();
        if owes {
            db.set_setting(TOLD, &boot.to_string());
            db.set_setting(SEEN, &newest(conn).to_string());
            if let Some(push) = not_back(&still_down(conn), &list(), &db, now) {
                ring(&push);
            }
            return;
        }
        let Some(seen) = db.setting(SEEN).and_then(|s| s.parse::<i64>().ok()) else {
            // the first look: what was before it is not news
            db.set_setting(SEEN, &newest(conn).to_string());
            return;
        };
        // each look reads what is new since the last one, not since the last news
        let (from, top) = (read.max(seen), newest(conn));
        let turns: Vec<Turn> = turns(conn, from).into_iter().filter(|t| t.id <= top).collect();
        self.read = top;
        let Some(last) = turns.last() else { return };
        db.set_setting(SEEN, &last.id.to_string());
        if up < QUIET {
            return;
        }
        let list = list();
        for push in turns.iter().filter_map(|t| tells(t, &list, &db, now)) {
            ring(&push);
        }
        cx.live.stale(&["apps", "checks"]);
    }
}

fn newest(conn: &Connection) -> i64 {
    conn.query_row("SELECT IFNULL(MAX(id), 0) FROM heartbeat", [], |r| r.get(0)).unwrap_or(0)
}

/// What turned from up to down or back after the record `seen`, oldest first.
#[must_use]
pub fn turns(conn: &Connection, seen: i64) -> Vec<Turn> {
    let sql = "SELECT h.id, h.monitor_id, m.name, h.status, IFNULL(h.msg, ''), CAST(strftime('%s', h.time) AS INTEGER),
                 (SELECT CAST(strftime('%s', d.time) AS INTEGER) FROM heartbeat d
                   WHERE d.monitor_id = h.monitor_id AND d.id < h.id AND d.important = 1 AND d.status = 0
                   ORDER BY d.id DESC LIMIT 1),
                 (SELECT p.status FROM heartbeat p
                   WHERE p.monitor_id = h.monitor_id AND p.id < h.id AND p.important = 1 AND p.status IN (0, 1)
                   ORDER BY p.id DESC LIMIT 1)
               FROM heartbeat h JOIN monitor m ON m.id = h.monitor_id
               WHERE h.id > ?1 AND h.important = 1 AND h.status IN (0, 1) AND m.type <> 'group' ORDER BY h.id";
    let Ok(mut statement) = conn.prepare(sql) else { return Vec::new() };
    let rows = statement.query_map([seen], |r| {
        let up = r.get::<_, i64>(3)? == 1;
        let before: Option<i64> = r.get(7)?;
        let turn = Turn {
            id: r.get(0)?,
            monitor: r.get(1)?,
            name: r.get(2)?,
            up,
            message: r.get(4)?,
            at: r.get(5)?,
            down_since: if up { r.get(6)? } else { None },
        };
        // a monitor's very first word that it is up is no news, nor is a down after a down
        Ok((turn, if up { before == Some(0) } else { before != Some(0) }))
    });
    rows.map(|rows| rows.flatten().filter(|(_, news)| *news).map(|(t, _)| t).collect()).unwrap_or_default()
}

/// The monitors that are down now, with since when.
fn still_down(conn: &Connection) -> Vec<Turn> {
    let sql = "SELECT h.id, m.id, m.name, IFNULL(h.msg, ''), CAST(strftime('%s', h.time) AS INTEGER) FROM monitor m
               JOIN heartbeat h ON h.id = (SELECT MAX(id) FROM heartbeat WHERE monitor_id = m.id)
               WHERE m.active = 1 AND m.type <> 'group' AND h.status = 0 ORDER BY m.name";
    let Ok(mut statement) = conn.prepare(sql) else { return Vec::new() };
    let rows = statement.query_map([], |r| {
        Ok(Turn {
            id: r.get(0)?,
            monitor: r.get(1)?,
            name: r.get(2)?,
            up: false,
            message: r.get(3)?,
            at: r.get(4)?,
            down_since: None,
        })
    });
    rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
}

fn app_of<'a>(turn: &Turn, list: &'a [apps::App]) -> Option<&'a apps::App> {
    list.iter().find(|a| a.monitor_id == Some(turn.monitor))
}

/// Whether nothing rings for it: muted, or stopped by the user.
fn quiet(turn: &Turn, list: &[apps::App], db: &Db, now: i64) -> bool {
    app_of(turn, list).is_some_and(|a| a.state == apps::State::Stopped || apps::is_muted(db, &a.id, now))
}

/// `3 minutes`, `1 hour`.
fn took(seconds: i64) -> String {
    let n = |n: i64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    match seconds.max(0) {
        s if s < 90 => "a minute".into(),
        s if s < 5400 => n((s + 30) / 60, "minute", "minutes"),
        s if s < 2 * 86_400 => n((s + 1800) / 3600, "hour", "hours"),
        s => n(s / 86_400, "day", "days"),
    }
}

/// The push for a turn; `None` where nothing rings for it. A mute until it is up ends with it.
pub fn tells(turn: &Turn, list: &[apps::App], db: &Db, now: i64) -> Option<Push> {
    let silent = quiet(turn, list, db, now);
    let app = app_of(turn, list);
    if turn.up
        && let Some(a) = app
        && apps::mutes(db).get(&a.id) == Some(&0)
    {
        apps::mute(db, &a.id, None);
    }
    if silent {
        return None;
    }
    let name = app.map_or(turn.name.as_str(), |a| a.name.as_str());
    let (title, words) = if turn.up {
        let down = turn.down_since.map(|since| format!("It was down for {}.", took(turn.at - since)));
        (format!("{name} is up again"), down.unwrap_or_else(|| "It answers.".into()))
    } else {
        let why = if turn.message.is_empty() { "It does not answer.".into() } else { apps::plain(&turn.message) };
        (format!("{name} is down"), why)
    };
    Some(Push {
        title,
        words: crate::redact::text(&words),
        go: app.map_or_else(|| "/server".into(), |a| format!("/apps/{}", a.id)),
        about: format!("monitor {}", turn.monitor),
        lasts: 3600,
        urgent: !turn.up,
    })
}

/// The one push ten minutes after a boot, for everything that is still down.
#[must_use]
pub fn not_back(down: &[Turn], list: &[apps::App], db: &Db, now: i64) -> Option<Push> {
    let names: Vec<String> = down
        .iter()
        .filter(|t| !quiet(t, list, db, now))
        .map(|t| app_of(t, list).map_or_else(|| t.name.clone(), |a| a.name.clone()))
        .collect();
    let said = match names.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [all @ .., last] => format!("{} and {last}", all.join(", ")),
    };
    let one = names.len() == 1;
    Some(Push {
        title: if one { format!("{said} did not come back") } else { format!("{} did not come back", names.len()) },
        words: format!("{said} {} still down, 10 minutes after the reboot.", if one { "is" } else { "are" }),
        go: "/".into(),
        about: "boot".into(),
        lasts: 3600,
        urgent: true,
    })
}
