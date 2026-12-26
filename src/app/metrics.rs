//! The numbers: memory, processor and heat as they are now, and the 97 readings a graph is drawn from.
//!
//! Spec: ARCHITECTURE.md § The app (Numbers). moi reads the machine itself, and keeps a reading a
//! minute for 24 hours; what is older, the disks' speed and each app come from Beszel, where there is
//! one. A reading nobody took is `None`: a gap in the graph, never a line drawn over it.

use std::path::Path;
use std::sync::Arc;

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
}

/// The processor's counters at a moment: how busy it was is the difference of two.
pub type Counters = Option<(u64, u64)>;

/// Read the machine; `before` is what the last reading left, and is left for the next.
pub fn now(host: &dyn Host, before: &mut Counters) -> Numbers {
    let meminfo = host.read_to_string(Path::new("/proc/meminfo")).unwrap_or_default();
    let kb =
        |key: &str| meminfo.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<f64>().ok());
    let gb = 1_048_576.0;
    let (total, free) = (kb("MemTotal:"), kb("MemAvailable:"));
    let counters = resources::cpu_counters(host);
    let cpu = before.zip(counters).and_then(|(a, b)| resources::cpu_percent(a, b)).map(|p| p as f64);
    *before = counters.or(*before);
    let stat = host.read_to_string(Path::new("/proc/stat")).unwrap_or_default();
    let cores = stat.lines().filter(|l| l.starts_with("cpu") && !l.starts_with("cpu ")).count();
    Numbers {
        mem: total.zip(free).map(|(t, f)| (t - f) / gb),
        mem_max: total.map(|t| t / gb),
        cpu,
        cores: (cores > 0).then_some(cores),
        heat: resources::cpu_temperature(host).map(|t| t as f64),
    }
}

/// Keep a reading, and let go of what is older than a day.
pub fn keep(db: &Db, at: i64, n: &Numbers) {
    let minute = at / 60 * 60;
    let c = db.conn();
    let _ = c.execute(
        "INSERT OR REPLACE INTO metrics (at, mem, cpu, heat) VALUES (?1, ?2, ?3, ?4)",
        (minute, n.mem, n.cpu, n.heat),
    );
    let _ = c.execute("DELETE FROM metrics WHERE at < ?1", [minute - KEPT]);
}

/// Keep the reading of this minute (the daemon, while the app is on).
///
/// The processor is measured from one minute to the next, whoever looks at the numbers meanwhile.
pub fn minute(cx: &crate::mcp::app::Cx, before: &mut Counters) {
    let Ok(loaded) = crate::config::load(cx.host.as_ref(), &cx.paths) else { return };
    let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    if let Ok(db) = state.open_db(cx.host.as_ref()) {
        keep(&db, crate::host::unix_seconds(cx.host.now()), &now(cx.host.as_ref(), before));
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
    app: Option<&super::apps::App>,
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
    let sum = |stats: &Value, parts: &[String], field: &str| {
        let of: Vec<f64> = stats
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["n"].as_str().is_some_and(|n| parts.iter().any(|p| p == n)))
            .filter_map(|c| c[field].as_f64())
            .collect();
        (!of.is_empty()).then(|| of.iter().sum::<f64>())
    };
    let total = || {
        let mut c = None;
        self::now(host.as_ref(), &mut c).mem_max.unwrap_or(16.0)
    };
    match metric {
        "mem" | "cpu" | "heat" => {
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
            let max = if metric == "mem" { total() } else { 100.0 };
            Ok(Graph { values, max })
        }
        "disk" => {
            let points: Vec<Point> = beszel(host, config, "system_stats", kind, from)
                .into_iter()
                .filter_map(|(at, s)| Some((at, s["dr"].as_f64()? + s["dw"].as_f64()?)))
                .collect();
            let values = sampled(&points, now, length, every);
            Ok(Graph { max: above(&values, 10.0), values })
        }
        "amem" | "acpu" => {
            let parts = &app.ok_or("no app has this name")?.parts;
            let field = if metric == "amem" { "m" } else { "c" };
            let points: Vec<Point> = beszel(host, config, "container_stats", kind, from)
                .into_iter()
                // Beszel counts containers in MB
                .filter_map(|(at, s)| Some((at, sum(&s, parts, field)? / if metric == "amem" { 1024.0 } else { 1.0 })))
                .collect();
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
        _ => {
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
    }
}

/// What each container uses now, from its own counters: gigabytes, and the processor's time so far in
/// microseconds.
pub fn container(host: &dyn Host, id: &str) -> Option<(f64, u64)> {
    let dirs = [format!("/sys/fs/cgroup/system.slice/docker-{id}.scope"), format!("/sys/fs/cgroup/docker/{id}")];
    let dir = dirs.iter().find(|d| host.exists(Path::new(&format!("{d}/memory.current"))))?;
    let read = |file: &str| host.read_to_string(Path::new(&format!("{dir}/{file}"))).unwrap_or_default();
    let field =
        |text: &str, key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok()).unwrap_or(0);
    let used: u64 = read("memory.current").trim().parse().ok()?;
    // as Docker counts it: without the files the kernel only keeps in case they are read again
    let cached = field(&read("memory.stat"), "inactive_file ");
    let time = field(&read("cpu.stat"), "usage_usec ");
    Some((used.saturating_sub(cached) as f64 / 1_073_741_824.0, time))
}

/// The numbers and their graphs as `moi metrics` prints them.
#[must_use]
pub fn as_json(numbers: &Numbers, graphs: &[(&str, Graph)]) -> Value {
    json!({ "now": numbers, "last_24_hours": graphs.iter().map(|(k, g)| ((*k).to_string(), json!(g))).collect::<serde_json::Map<_, _>>() })
}
