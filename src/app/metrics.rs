//! The numbers: memory, processor and heat as they are now, and the 97 readings a graph is drawn from.
//!
//! Spec: ARCHITECTURE.md § The app (Numbers). moi reads the machine itself, and keeps a reading a
//! minute for 24 hours, and of each app one every five minutes, the hours for a month; what is older
//! comes from Beszel, where there is one. A reading nobody took is `None`: a gap in the graph, never a
//! line drawn over it.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::checks::resources;
use crate::config::Config;
use crate::host::Host;
use crate::state::db::Db;

/// How many readings a graph has: one each quarter of an hour of a day, and the last.
pub const POINTS: usize = 97;
/// How long moi keeps its own readings.
const KEPT: i64 = 24 * 3600 + 900;
/// How far apart the readings of the apps are, and how long the hours they become are kept.
const APPS_EVERY: i64 = 300;
const APPS_KEPT: i64 = 30 * 86_400 + 3600;
const MB: f64 = 1_048_576.0;

/// The machine now. What it does not say is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Numbers {
    /// Gigabytes in use, and in all.
    pub mem: Option<f64>,
    pub mem_max: Option<f64>,
    /// Percent of all cores.
    pub cpu: Option<f64>,
    pub cores: Option<usize>,
    /// Degrees Celsius.
    pub heat: Option<f64>,
    /// Megabytes a second, read from all disks and written to them.
    pub disk: Option<f64>,
    /// Gigabytes of swap in use, and in all.
    pub swap: Option<f64>,
    pub swap_max: Option<f64>,
}

/// What the kernel only counts up, at a moment: how busy it was is the difference of two.
#[derive(Debug, Clone, Copy, Default)]
pub struct Counters {
    cpu: Option<(u64, u64)>,
    /// When, in seconds, and the bytes all disks moved until then.
    disks: Option<(f64, u64)>,
}

/// How far back one number looks. A single second says 69 percent, then 27, then 63 of a machine that is as
/// busy as before.
pub const OVER: Duration = Duration::from_secs(15);
/// A look that is older says nothing of now.
const OLD: Duration = Duration::from_secs(90);

/// The last looks at the machine: what the processor, the heat and the disks are measured over.
#[derive(Debug, Default)]
pub struct Looks(VecDeque<Look>);

#[derive(Debug)]
struct Look {
    at: Duration,
    counters: Counters,
    heat: Option<f64>,
}

impl Looks {
    /// Keep one, and let go of what no number looks back to any more.
    pub fn keep(&mut self, at: Duration, counters: Counters, heat: Option<f64>) {
        self.0.push_back(Look { at, counters, heat });
        while self.0.get(1).is_some_and(|next| next.at + OVER <= at)
            || self.0.front().is_some_and(|first| first.at + OLD < at)
        {
            self.0.pop_front();
        }
    }

    /// The machine now: how busy it was, how warm, and what its disks moved, since [`OVER`] ago.
    pub fn now(&mut self, host: &dyn Host) -> Numbers {
        let at = host.monotonic();
        self.0.retain(|look| look.at + OLD >= at);
        let mut counters = self.0.front().map(|look| look.counters).unwrap_or_default();
        let mut numbers = now(host, &mut counters);
        self.keep(at, counters, numbers.heat);
        let heats: Vec<f64> = self.0.iter().filter_map(|look| look.heat).collect();
        if numbers.heat.is_some() {
            numbers.heat = Some((heats.iter().sum::<f64>() / heats.len() as f64 * 10.0).round() / 10.0);
        }
        numbers
    }
}

/// The bytes all physical disks have read and written since the boot.
fn moved(host: &dyn Host) -> Option<u64> {
    let stat = host.read_to_string(Path::new("/proc/diskstats")).ok()?;
    let disks = crate::checks::storage::physical(host);
    stat.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let sectors = |i: usize| f.get(i)?.parse::<u64>().ok();
            // a sector is 512 bytes here, whatever the disk's own are
            disks.iter().any(|d| Some(&d.as_str()) == f.get(2)).then(|| Some((sectors(5)? + sectors(9)?) * 512))?
        })
        .reduce(|a, b| a + b)
}

/// Read the machine; `before` is what the last reading left, and is left for the next.
pub fn now(host: &dyn Host, before: &mut Counters) -> Numbers {
    let meminfo = host.read_to_string(Path::new("/proc/meminfo")).unwrap_or_default();
    let kb =
        |key: &str| meminfo.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<f64>().ok());
    let gb = 1_048_576.0;
    let (total, free) = (kb("MemTotal:"), kb("MemAvailable:"));
    let counters = resources::cpu_counters(host);
    let cpu = before.cpu.zip(counters).and_then(|(a, b)| resources::cpu_percent(a, b)).map(|p| p as f64);
    before.cpu = counters.or(before.cpu);
    let time = host.now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let disks = moved(host).map(|bytes| (time, bytes));
    let disk = before.disks.zip(disks).filter(|(a, b)| b.0 > a.0 && b.1 >= a.1);
    let disk = disk.map(|(a, b)| (b.1 - a.1) as f64 / MB / (b.0 - a.0));
    before.disks = disks;
    let stat = host.read_to_string(Path::new("/proc/stat")).unwrap_or_default();
    let cores = stat.lines().filter(|l| l.starts_with("cpu") && !l.starts_with("cpu ")).count();
    Numbers {
        mem: total.zip(free).map(|(t, f)| (t - f) / gb),
        mem_max: total.map(|t| t / gb),
        cpu,
        cores: (cores > 0).then_some(cores),
        heat: resources::cpu_temperature(host).map(|t| t as f64),
        disk: disk.map(|d| (d * 10.0).round() / 10.0),
        swap: kb("SwapTotal:").zip(kb("SwapFree:")).map(|(t, f)| (t - f) / gb),
        swap_max: kb("SwapTotal:").map(|t| t / gb),
    }
}

/// Keep a reading, and let go of what is older than a day.
pub fn keep(db: &Db, at: i64, n: &Numbers) {
    let minute = at / 60 * 60;
    let c = db.conn();
    let _ = c.execute(
        "INSERT OR REPLACE INTO metrics (at, mem, cpu, heat, disk, swap) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (minute, n.mem, n.cpu, n.heat, n.disk, n.swap),
    );
    let _ = c.execute("DELETE FROM metrics WHERE at < ?1", [minute - KEPT]);
}

/// Keep the reading of this minute (the daemon, while the app is on).
///
/// The processor is measured from one minute to the next, whoever looks at the numbers meanwhile.
pub fn minute(cx: &crate::mcp::app::Cx, before: &mut Counters) {
    let Ok(loaded) = crate::config::load(cx.host.as_ref(), &cx.paths) else { return };
    let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    let Ok(db) = state.open_db(cx.host.as_ref()) else { return };
    let at = crate::host::unix_seconds(cx.host.now());
    let numbers = now(cx.host.as_ref(), before);
    keep(&db, at, &numbers);
    // whoever opens a page now sees at once how busy the last minute was
    cx.live.looked(cx.host.monotonic(), *before, numbers.heat);
    if loaded.config.app.pages != crate::config::Pages::All {
        return;
    }
    // looked at each minute, so that how busy an app is can be said of the last one at any moment
    let used = cx.live.used(&cx.host, Duration::from_secs(APPS_EVERY.unsigned_abs()));
    let last: i64 =
        db.conn().query_row("SELECT IFNULL(MAX(at), 0) FROM app_metrics", [], |r| r.get(0)).unwrap_or_default();
    if at / APPS_EVERY > last / APPS_EVERY
        && let Ok(mut apps) = super::apps::list(&cx.host, &loaded, &db)
    {
        share_out(&mut apps, &used);
        keep_apps(&db, at, &apps);
    }
}

/// Keep a reading of every app, and make hours of what is older than a day.
pub fn keep_apps(db: &Db, at: i64, apps: &[super::apps::App]) {
    use super::apps::State;
    let slot = at / APPS_EVERY * APPS_EVERY;
    let c = db.conn();
    let kept = c.unchecked_transaction().and_then(|t| {
        for app in apps {
            let up = match app.state {
                State::Stopped => None,
                // nothing says whether it is up: it has no container here, and nobody asks it
                _ if app.parts.is_empty() && !app.monitor => None,
                State::Down => Some(0.0),
                _ => Some(1.0),
            };
            t.execute(
                "INSERT OR REPLACE INTO app_metrics (app, at, mem, cpu, up) VALUES (?1, ?2, ?3, ?4, ?5)",
                (&app.id, slot, app.memory, app.cpu, up),
            )?;
        }
        if slot % 3600 == 0 {
            let day = days_end(at);
            t.execute(
                "INSERT OR REPLACE INTO app_metrics (app, at, mem, cpu, up)
                 SELECT app, at / 3600 * 3600, AVG(mem), AVG(cpu), AVG(up) FROM app_metrics WHERE at < ?1 GROUP BY app, at / 3600",
                [day],
            )?;
            t.execute(
                "DELETE FROM app_metrics WHERE (at < ?1 AND at % 3600 <> 0) OR at < ?2",
                [day, slot - APPS_KEPT],
            )?;
        }
        t.commit()
    });
    // a full disk costs the reading and nothing else
    let _ = kept;
}

/// Before this moment there are only hours of the apps.
const fn days_end(now: i64) -> i64 {
    (now - 25 * 3600) / 3600 * 3600
}

/// Whether an app was up, as moi's own looks have it: each hour of the last 24, and the share of the
/// day and of the month. For an app that Uptime Kuma does not ask.
pub fn own_history(db: &Db, app: &mut super::apps::App, now: i64) {
    let points = own_app(db, "up", &app.id, now - 30 * 86_400);
    let hour = |back: i64| (now / 3600 - back) * 3600;
    for (i, slot) in app.day.iter_mut().enumerate() {
        let from = hour(23 - i64::try_from(i).unwrap_or(0));
        let mut of = points.iter().filter(|(at, _)| (from..from + 3600).contains(at)).peekable();
        *slot = of.peek().is_some().then(|| u8::from(of.all(|(_, up)| *up >= 1.0)));
    }
    let share = |from: i64| {
        // an hour counts as much as the twelve readings it was made of
        let weight = |at: i64| if at < days_end(now) { 12.0 } else { 1.0 };
        let of = points.iter().filter(|(at, _)| *at >= from);
        let (up, all) = of.fold((0.0, 0.0), |(up, all), (at, v)| (up + v * weight(*at), all + weight(*at)));
        (all > 0.0).then_some(up / all)
    };
    app.up24 = share(now - 86_400);
    app.up30 = share(0);
}

/// moi's own readings of an app.
fn own_app(db: &Db, column: &str, app: &str, from: i64) -> Vec<Point> {
    db.conn()
        .prepare(&format!(
            "SELECT at, {column} FROM app_metrics WHERE app = ?1 AND at >= ?2 AND {column} IS NOT NULL ORDER BY at"
        ))
        .and_then(|mut s| s.query_map((app, from), |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// What a container uses, or a unit of moi's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    pub name: String,
    /// Docker's own short description of it.
    pub container: Value,
    /// Gigabytes, and percent of all cores.
    pub mem: f64,
    pub cpu: Option<f64>,
}

/// Give each app what its containers use, and what the others of its Compose project do where it is the
/// project's only app; what is left are the containers of no app.
pub fn share_out(apps: &mut [super::apps::App], used: &[Used]) -> Vec<Used> {
    let project = |u: &Used| {
        let labels = crate::docker::labels(&u.container);
        labels["com.docker.compose.project"].as_str().filter(|p| !p.is_empty()).map(str::to_string)
    };
    let mut projects: Vec<(String, usize)> = Vec::new();
    for (i, app) in apps.iter().enumerate() {
        projects.extend(used.iter().filter(|u| app.parts.contains(&u.name)).filter_map(project).map(|p| (p, i)));
    }
    projects.dedup();
    let mut of: Vec<(f64, Option<f64>, bool)> = vec![(0.0, None, false); apps.len()];
    let mut left = Vec::new();
    for u in used {
        let is = |a: &super::apps::App| a.parts.contains(&u.name) || a.units.contains(&u.name.as_str());
        let mut mine: Vec<usize> = (0..apps.len()).filter(|i| is(&apps[*i])).collect();
        if mine.is_empty()
            && let Some(p) = project(u)
        {
            mine = projects.iter().filter(|(q, _)| *q == p).map(|(_, i)| *i).collect();
            mine.dedup();
            if mine.len() > 1 {
                mine.clear();
            }
        }
        if mine.is_empty() {
            left.push(u.clone());
        }
        for i in mine {
            of[i].0 += u.mem;
            of[i].1 = of[i].1.zip(u.cpu).map(|(a, b)| a + b).or(of[i].1).or(u.cpu);
            of[i].2 = true;
        }
    }
    for (app, (mem, cpu, any)) in apps.iter_mut().zip(of) {
        app.memory = any.then(|| hundredths(mem));
        app.cpu = cpu.map(|c| (c * 10.0).round() / 10.0);
    }
    left
}

fn hundredths(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

/// What the containers of no app use, under a name for people: the app that its image is, else the
/// container or the service.
#[must_use]
pub fn rest(left: &[Used], deployers: &crate::deployers::Deployers) -> Vec<(String, f64, Option<f64>)> {
    let mut out: Vec<(String, f64, Option<f64>)> = Vec::new();
    for u in left {
        let service = crate::routes::lan::service_of(&u.container);
        let owner = if service.is_empty() { u.name.clone() } else { service.to_string() };
        let image = u.container["Image"].as_str().unwrap_or_default();
        let called = crate::apps::called(image, &owner);
        let called = if called == owner && deployers.by(&u.container).is_some() { untailed(&owner) } else { called };
        let name = if super::apps::OWN_UNITS.contains(&u.name.as_str()) {
            "moi".to_string()
        } else {
            crate::monitors::capital_case(called)
        };
        let cpu = u.cpu;
        match out.iter_mut().find(|(n, ..)| *n == name) {
            Some(row) => {
                row.1 += u.mem;
                row.2 = row.2.zip(cpu).map(|(a, b)| a + b).or(row.2).or(cpu);
            }
            None => out.push((name, u.mem, cpu)),
        }
    }
    for row in &mut out {
        row.1 = hundredths(row.1);
        row.2 = row.2.map(|c| (c * 10.0).round() / 10.0);
    }
    out
}

/// A service's name without the six letters a deployer puts after it to make it its own:
/// `shop-website-k3v9qa` → `shop-website`.
pub(super) fn untailed(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((bare, tail))
            if bare.contains('-')
                && tail.len() == 6
                && tail.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) =>
        {
            bare
        }
        _ => name,
    }
}

/// One reading: when, and what.
type Point = (i64, f64);

/// What a graph is drawn from: 97 readings, the last one now, and the most its axis holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Graph {
    pub values: Vec<Option<f64>>,
    pub max: f64,
}

/// How long a range is, and the kind of record Beszel keeps for it.
fn range(key: &str) -> Option<(i64, &'static str)> {
    Some(match key {
        "1h" => (3600, "1m"),
        "24h" => (86_400, "20m"),
        "7d" => (7 * 86_400, "120m"),
        "30d" => (30 * 86_400, "480m"),
        _ => return None,
    })
}

/// The readings of `points` as a graph has them: each the average around its moment, a gap where
/// there is none. `every` is how far apart readings are at most: closer together than the graph's own
/// steps they are averaged, further apart the line goes straight from one to the next.
#[must_use]
pub fn sampled(points: &[Point], now: i64, length: i64, every: i64) -> Vec<Option<f64>> {
    let step = length as f64 / (POINTS - 1) as f64;
    let reach = every as f64 * 1.6;
    (0..POINTS)
        .map(|i| {
            let at = (now - length) as f64 + step * i as f64;
            let near: Vec<f64> =
                points.iter().filter(|(t, _)| (*t as f64 - at).abs() <= step / 2.0).map(|(_, v)| *v).collect();
            if !near.is_empty() {
                return Some(near.iter().sum::<f64>() / near.len() as f64);
            }
            let before = points.iter().rfind(|(t, _)| (*t as f64) <= at);
            let after = points.iter().find(|(t, _)| *t as f64 > at);
            match (before, after) {
                (Some((t0, a)), Some((t1, b))) if (*t1 - *t0) as f64 <= reach => {
                    Some(a + (b - a) * (at - *t0 as f64) / (*t1 - *t0) as f64)
                }
                // the last reading stands until the next is due
                (Some((t, v)), None) if at - *t as f64 <= reach => Some(*v),
                _ => None,
            }
        })
        .collect()
}

/// A round number above every reading: 40 for 31.
fn above(values: &[Option<f64>], least: f64) -> f64 {
    let top = values.iter().flatten().fold(least, |a, b| a.max(*b)) * 1.15;
    let digit = 10f64.powf(top.log10().floor());
    [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0].iter().map(|m| m * digit).find(|m| *m >= top).unwrap_or(top)
}

/// moi's own readings of a column of the last day.
fn own(db: &Db, column: &str, from: i64) -> Vec<Point> {
    db.conn()
        .prepare(&format!("SELECT at, {column} FROM metrics WHERE at >= ?1 AND {column} IS NOT NULL ORDER BY at"))
        .and_then(|mut s| s.query_map([from], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// What Beszel recorded of this server, or of its containers, since `from`.
fn beszel(host: &Arc<dyn Host>, config: &Config, of: &str, kind: &str, from: i64) -> Vec<(i64, Value)> {
    let Ok(open) = crate::beszel::open(host, config) else { return Vec::new() };
    let Ok(system) = crate::beszel::this_server(&open.hub) else { return Vec::new() };
    open.hub.records(of, &system, kind, from).unwrap_or_default()
}

/// The readings of a metric over a range, for `app`'s containers where it is one of an app's.
///
/// # Errors
/// When there is no such metric or range.
pub fn graph(
    host: &Arc<dyn Host>,
    loaded: &crate::config::Loaded,
    db: &Db,
    metric: &str,
    key: &str,
    app: Option<&super::apps::Under>,
) -> Result<Graph, String> {
    let config = &loaded.config;
    let now = crate::host::unix_seconds(host.now());
    let (length, kind) = range(key).ok_or("moi has no such range")?;
    let from = now - length;
    let every = match key {
        "1h" => 90,
        "24h" => 1200,
        "7d" => 7200,
        _ => 28_800,
    };
    let sum = |stats: &Value, app: &super::apps::Under, field: &str| {
        // a task of a Swarm service has another name after each start
        let task = format!("{}.", app.service);
        let is = |n: &str| app.parts.iter().any(|p| p == n) || (!app.service.is_empty() && n.starts_with(&task));
        let of: Vec<f64> = stats
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["n"].as_str().is_some_and(is))
            .filter_map(|c| c[field].as_f64())
            .collect();
        (!of.is_empty()).then(|| of.iter().sum::<f64>())
    };
    let total = || self::now(host.as_ref(), &mut Counters::default());
    match metric {
        "mem" | "cpu" | "heat" | "disk" | "swap" => {
            let mut points = Vec::new();
            let mine = if length <= 86_400 { own(db, metric, from) } else { Vec::new() };
            // what moi has not read itself, where Beszel did
            let first = mine.first().map_or(now, |p| p.0);
            if first > from + every * 2 {
                points = beszel(host, config, "system_stats", kind, from)
                    .into_iter()
                    .filter(|(at, _)| *at < first)
                    .filter_map(|(at, s)| Some((at, server_value(metric, &s)?)))
                    .collect();
            }
            points.extend(mine);
            let values = sampled(&points, now, length, every);
            let max = match metric {
                "mem" => total().mem_max.unwrap_or(16.0),
                // a server without swap has none to be a part of
                "swap" => total().swap_max.filter(|all| *all > 0.0).unwrap_or(1.0),
                "disk" => above(&values, 10.0),
                _ => 100.0,
            };
            Ok(Graph { values, max })
        }
        "amem" | "acpu" => {
            let app = app.ok_or("no app has this name")?;
            let (column, field) = if metric == "amem" { ("mem", "m") } else { ("cpu", "c") };
            let mine = own_app(db, column, &app.id, from);
            let first = mine.first().map_or(now, |p| p.0);
            let every = every.max(APPS_EVERY);
            let mut points = Vec::new();
            if first > from + every * 2 {
                points = beszel(host, config, "container_stats", kind, from)
                    .into_iter()
                    .filter(|(at, _)| *at < first)
                    // Beszel counts containers in MB
                    .filter_map(|(at, s)| {
                        Some((at, sum(&s, app, field)? / if metric == "amem" { 1024.0 } else { 1.0 }))
                    })
                    .collect();
            }
            points.extend(mine);
            let values = sampled(&points, now, length, every);
            Ok(Graph { max: above(&values, if metric == "amem" { 0.2 } else { 4.0 }), values })
        }
        "ping" => {
            let id = app.ok_or("no app has this name")?.monitor_id.ok_or("nothing asks this app")?;
            let docker = crate::docker::Docker::new(Arc::clone(host));
            let points = crate::monitors::local_inventory(host.as_ref(), config, &docker)
                .ok()
                .and_then(|k| host.real_path(Path::new(&k.db)).ok())
                .and_then(|p| crate::monitors::inventory::pings(&p, id, from))
                .unwrap_or_default();
            let values = sampled(&points, now, length, every.max(300));
            Ok(Graph { max: above(&values, 50.0), values })
        }
        "dns" => {
            let hours = super::state::adguard_hours(host, loaded, db);
            let points: Vec<Point> = hours
                .iter()
                .enumerate()
                .map(|(i, share)| (now - (hours.len() as i64 - 1 - i as i64) * 3600, share * 100.0))
                .collect();
            let values = sampled(&points, now, length.min(86_400), 3600);
            Ok(Graph { max: above(&values, 10.0), values })
        }
        _ => Err("moi has no such metric".into()),
    }
}

/// A metric of the server in a record of Beszel's.
fn server_value(metric: &str, s: &Value) -> Option<f64> {
    match metric {
        "mem" => s["mu"].as_f64(),
        "cpu" => s["cpu"].as_f64(),
        "disk" => {
            let two = |v: &Value| Some(v[0].as_f64()? + v[1].as_f64()?);
            // the disk of the system, and each other one it was told of
            let more = s["efs"].as_object().into_iter().flatten();
            let more: f64 = more.filter_map(|(_, d)| Some(d["rb"].as_f64()? + d["wb"].as_f64()?)).sum();
            two(&s["dio"]).map(|b| (b + more) / MB).or_else(|| Some(s["dr"].as_f64()? + s["dw"].as_f64()?))
        }
        "swap" => s["su"].as_f64(),
        "heat" => {
            let all = s["t"].as_object()?;
            let of = |name: &str| {
                all.iter().filter(|(k, _)| k.contains(name)).filter_map(|(_, v)| v.as_f64()).reduce(f64::max)
            };
            of("package")
                .or_else(|| of("tctl"))
                .or_else(|| of("coretemp"))
                .or_else(|| of("k10temp"))
                .or_else(|| of("cpu"))
        }
        _ => None,
    }
}

/// What each container uses now, from its own counters: gigabytes, and the processor's time so far in
/// microseconds.
pub fn container(host: &dyn Host, id: &str) -> Option<(f64, u64)> {
    let dirs = [
        format!("/sys/fs/cgroup/system.slice/docker-{id}.scope"),
        format!("/sys/fs/cgroup/docker/{id}"),
        // a unit of systemd, by its whole name
        format!("/sys/fs/cgroup/system.slice/{id}"),
    ];
    let dir = dirs.iter().find(|d| host.exists(Path::new(&format!("{d}/memory.current"))))?;
    let read = |file: &str| host.read_to_string(Path::new(&format!("{dir}/{file}"))).unwrap_or_default();
    let field =
        |text: &str, key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok()).unwrap_or(0);
    let used: u64 = read("memory.current").trim().parse().ok()?;
    // what it holds: without what the kernel keeps for it only in case it is asked for again, the files it read and
    // the names it walked past, and gives to whoever needs the room
    let stat = read("memory.stat");
    let of = |key: &str| field(&stat, key);
    let cached = of("file ").saturating_sub(of("shmem ")) + of("slab_reclaimable ");
    let time = field(&read("cpu.stat"), "usage_usec ");
    Some((used.saturating_sub(cached) as f64 / 1_073_741_824.0, time))
}

/// The numbers and their graphs as `moi metrics` prints them.
#[must_use]
pub fn as_json(at: i64, numbers: &Numbers, graphs: &[(&str, Graph)]) -> Value {
    let unit = |metric: &str| match metric {
        "mem" | "swap" => "GB",
        "cpu" => "%",
        "heat" => "°C",
        _ => "MB/s",
    };
    let step = 86_400 / i64::try_from(POINTS - 1).unwrap_or(1);
    let graphs: serde_json::Map<String, Value> = graphs
        .iter()
        .map(|(metric, g)| {
            // the first reading is of `from`, each one after it `step_seconds` later, the last of `to`
            let doc = json!({ "unit": unit(metric), "from": at - 86_400, "to": at, "step_seconds": step, "values": g.values, "max": g.max });
            ((*metric).to_string(), doc)
        })
        .collect();
    json!({
        "at": at,
        "units": { "mem": "GB", "swap": "GB", "cpu": "%", "heat": "°C", "disk": "MB/s" },
        "now": numbers,
        "last_24_hours": graphs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_number_of_beszels_is_its_own() {
        let record = json!({
            "mu": 5.5, "cpu": 12.0, "s": 4.0, "su": 1.8, "dio": [1_048_576, 1_048_576],
            "t": { "coretemp_package_id_0": 52.0, "nvme": 41.0 }
        });
        let of = |metric: &str| server_value(metric, &record);
        assert_eq!((of("mem"), of("cpu"), of("swap"), of("heat")), (Some(5.5), Some(12.0), Some(1.8), Some(52.0)));
        assert_eq!(of("disk"), Some(2.0));
        // a server without swap says nothing of it, and what moi does not know is no other number
        assert_eq!(server_value("swap", &json!({ "t": { "cpu": 50.0 } })), None);
        assert_eq!(of("noise"), None);
    }
}
