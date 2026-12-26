//! What Uptime Kuma has, read from its database without credentials and without ever writing to it.
//! Schemas differ between Kuma 1.23 and 2.x, so every column and table is optional.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use crate::docker::Docker;
use crate::host::Host;

/// One monitor as Kuma stores it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct KumaMonitor {
    pub id: i64,
    pub name: String,
    /// Kuma's type: `push`, `docker`, `http`, `keyword`, `group`, …
    pub kind: String,
    /// `false` when paused.
    pub active: bool,
    pub interval: Option<i64>,
    pub retries: Option<i64>,
    /// `retryInterval` and `resendInterval`.
    pub retry_interval: Option<i64>,
    pub resend: Option<i64>,
    pub push_token: Option<String>,
    pub docker_container: Option<String>,
    pub docker_host: Option<i64>,
    pub url: Option<String>,
    /// What `port`, `ping` and `dns` monitors probe.
    pub hostname: Option<String>,
    pub port: Option<i64>,
    /// The server a `dns` monitor asks, and the record type it asks for.
    pub dns_server: Option<String>,
    pub dns_type: Option<String>,
    /// Kuma's free text; `Managed by moi (<owner key>)` on a monitor moi made.
    pub description: Option<String>,
    /// The headers an http monitor sends, as Kuma keeps them (JSON). Never printed: it can hold the key
    /// an app publishes.
    #[serde(skip)]
    pub headers: Option<String>,
    /// The group monitor it is in.
    pub parent: Option<i64>,
    pub tags: Vec<String>,
    pub notifications: Vec<String>,
    /// Latest heartbeat: `up`, `down`, `pending`, `maintenance`.
    pub last_status: Option<String>,
    /// When the latest heartbeat was (unix seconds); only from Kuma's database.
    #[serde(skip)]
    pub last_beat: Option<i64>,
}

/// Whose a monitor is (ARCHITECTURE.md § Monitors, "Whose a monitor is").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose<'a> {
    /// moi's, for this owner key: the tag `moi` and the description say so.
    Moi(&'a str),
    /// The user's: tagged `manual`. moi never changes it and makes none beside it.
    Manual,
    /// Somebody made it: changed or deleted only after a question.
    Other,
}

impl KumaMonitor {
    /// The owner key its description names, whoever the monitor belongs to.
    pub fn owner_key(&self) -> Option<&str> {
        super::owner_key(self.description.as_deref()?)
    }

    fn tagged(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// Tag and description decide, and nothing else does: not the name, not what it checks.
    pub fn whose(&self) -> Whose<'_> {
        match self.owner_key() {
            _ if self.tagged(super::MANUAL_TAG) => Whose::Manual,
            Some(key) if self.tagged(super::TAG) => Whose::Moi(key),
            _ => Whose::Other,
        }
    }

    /// A monitor that pings healthchecks.io: the watchdog that notices when Kuma itself is gone.
    pub fn is_watchdog(&self) -> bool {
        let host = self
            .url
            .as_deref()
            .and_then(|u| u.split("://").nth(1))
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default();
        // moi's own may ping a Healthchecks the user hosts under any name
        host == "hc-ping.com" || host.contains("healthchecks") || self.whose() == Whose::Moi(super::WATCHDOG)
    }
}

/// Kuma's monitors and what they can be attached to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Inventory {
    /// Host path of the database this was read from.
    pub db: String,
    pub monitors: Vec<KumaMonitor>,
    pub notifications: Vec<(i64, String)>,
    /// Kuma's type of each notification, by its name (`smtp`, `ntfy`, …), where it could be read.
    #[serde(skip)]
    pub kinds: std::collections::BTreeMap<String, String>,
    pub tags: Vec<(i64, String)>,
    /// Kuma's version, where Kuma itself was asked; empty when read from its database.
    #[serde(skip)]
    pub version: String,
}

impl Inventory {
    pub fn by_id(&self, id: i64) -> Option<&KumaMonitor> {
        self.monitors.iter().find(|m| m.id == id)
    }
}

/// Open Kuma's database without ever writing to it: read-only, and where SQLite cannot do that (it
/// may not create the WAL's index beside a database of another user's), a copy of the database with
/// its WAL, folded together. Never the file alone as immutable: Kuma's newest writes are in its WAL,
/// and without them a monitor moi paused a minute ago read as watching, and one made a minute ago as
/// not there.
pub(crate) fn open_read_only(real: &Path) -> Option<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    // an empty monitor table is still a Kuma database: preparing the query is the test
    let kuma = |conn: Connection| {
        let is = conn.prepare("SELECT 1 FROM monitor LIMIT 1").is_ok();
        is.then_some(conn)
    };
    if let Some(conn) =
        Connection::open_with_flags(format!("file:{}?mode=ro", real.display()), flags).ok().and_then(kuma)
    {
        return Some(conn);
    }
    copied(real).and_then(kuma)
}

/// A private copy of the database at `real` and of its WAL, with the WAL folded in; the copy's files
/// are gone from the disk once it is open.
fn copied(real: &Path) -> Option<Connection> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("moi-kuma-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).ok()?;
    let copy = dir.join("kuma.db");
    let opened = (|| {
        std::fs::copy(real, &copy).ok()?;
        let wal = real.with_file_name(format!("{}-wal", real.file_name()?.to_string_lossy()));
        if wal.exists() {
            std::fs::copy(&wal, dir.join("kuma.db-wal")).ok()?;
        }
        let conn = Connection::open(&copy).ok()?;
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).ok();
        conn.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(())).ok();
        Some(conn)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    opened
}

/// Where the Kuma container keeps its database on the host: the source of its `/app/data` mount.
pub fn locate(host: &dyn Host, docker: &Docker) -> Option<String> {
    let containers = docker.containers_inspect().ok()?;
    let mounts = containers.iter().flat_map(|c| {
        let image = c["Config"]["Image"].as_str().unwrap_or_default();
        c["Mounts"].as_array().into_iter().flatten().map(move |m| {
            (image, m["Destination"].as_str().unwrap_or_default(), m["Source"].as_str().unwrap_or_default())
        })
    });
    database_in(host, mounts)
}

/// Kuma's database among `mounts` (image, destination, source), as Docker's answer or the snapshot's
/// copy of it gives them: the one rule both [`locate`] and the snapshot follow (docs/sources.md).
pub fn database_in<'a>(
    host: &dyn Host,
    mounts: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> Option<String> {
    mounts
        .into_iter()
        .filter(|(image, destination, source)| {
            image.contains("uptime-kuma") && *destination == "/app/data" && !source.is_empty()
        })
        .map(|(_, _, source)| format!("{}/kuma.db", source.trim_end_matches('/')))
        .find(|db| host.exists(Path::new(db)))
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1)).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// Read the inventory from a database at this host path.
pub fn read(host: &dyn Host, db: &str) -> Option<Inventory> {
    let conn = open_read_only(&host.real_path(Path::new(db)).ok()?)?;
    let have = columns(&conn, "monitor");
    // a column this Kuma version does not have reads as NULL
    let column = |name: &str| if have.iter().any(|c| c == name) { name.to_string() } else { format!("NULL AS {name}") };
    let wanted = [
        "id",
        "name",
        "type",
        "active",
        "interval",
        "maxretries",
        "push_token",
        "docker_container",
        "docker_host",
        "url",
        "parent",
        "hostname",
        "port",
        "dns_resolve_server",
        "dns_resolve_type",
        "description",
        "headers",
        "retry_interval",
        "resend_interval",
    ];
    let sql = format!("SELECT {} FROM monitor ORDER BY id", wanted.map(column).join(", "));
    let text = |r: &rusqlite::Row<'_>, i: usize| r.get::<_, Option<String>>(i).ok().flatten().filter(|s| !s.is_empty());
    let int = |r: &rusqlite::Row<'_>, i: usize| r.get::<_, Option<i64>>(i).ok().flatten();
    let mut monitors: Vec<KumaMonitor> = conn
        .prepare(&sql)
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok(KumaMonitor {
                    id: r.get(0)?,
                    name: text(r, 1).unwrap_or_default(),
                    kind: text(r, 2).unwrap_or_default(),
                    active: int(r, 3).unwrap_or(1) != 0,
                    interval: int(r, 4),
                    retries: int(r, 5),
                    retry_interval: int(r, 17),
                    resend: int(r, 18),
                    push_token: text(r, 6),
                    docker_container: text(r, 7),
                    docker_host: int(r, 8).filter(|id| *id != 0),
                    url: text(r, 9),
                    parent: int(r, 10).filter(|id| *id != 0),
                    hostname: text(r, 11),
                    port: int(r, 12).filter(|p| *p != 0),
                    dns_server: text(r, 13),
                    dns_type: text(r, 14),
                    description: text(r, 15),
                    headers: text(r, 16),
                    ..KumaMonitor::default()
                })
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let pairs = |sql: &str| -> Vec<(i64, String)> {
        conn.prepare(sql)
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()))
            .unwrap_or_default()
    };
    let attached = pairs(
        "SELECT mn.monitor_id, n.name FROM monitor_notification mn JOIN notification n ON n.id = mn.notification_id ORDER BY n.name",
    );
    let tagged =
        pairs("SELECT mt.monitor_id, t.name FROM monitor_tag mt JOIN tag t ON t.id = mt.tag_id ORDER BY t.name");
    for monitor in &mut monitors {
        let of =
            |list: &[(i64, String)]| list.iter().filter(|(id, _)| *id == monitor.id).map(|(_, v)| v.clone()).collect();
        monitor.notifications = of(&attached);
        monitor.tags = of(&tagged);
        let last = conn
            .query_row(
                "SELECT status, time FROM heartbeat WHERE monitor_id = ?1 ORDER BY time DESC LIMIT 1",
                [monitor.id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .ok();
        // Kuma writes `2026-11-26 16:55:00.123` in UTC
        monitor.last_beat = last
            .as_ref()
            .and_then(|(_, time)| time.as_deref())
            .and_then(|t| crate::host::parse_rfc3339(&format!("{}Z", t.get(..19).unwrap_or(t))))
            .map(crate::host::unix_seconds);
        monitor.last_status = last.map(|(status, _)| status).map(|status| {
            ["down", "up", "pending", "maintenance"]
                .get(usize::try_from(status).unwrap_or(usize::MAX))
                .copied()
                .unwrap_or("unknown")
                .to_string()
        });
    }
    // a notification's settings are one JSON text; only its type is read here, never a secret in it
    let kinds = pairs("SELECT id, config FROM notification ORDER BY id")
        .into_iter()
        .filter_map(|(_, config)| {
            let config: serde_json::Value = serde_json::from_str(&config).ok()?;
            Some((config["name"].as_str()?.to_string(), config["type"].as_str()?.to_string()))
        })
        .collect();
    Some(Inventory {
        db: db.to_string(),
        monitors,
        kinds,
        notifications: pairs("SELECT id, name FROM notification ORDER BY id"),
        tags: pairs("SELECT id, name FROM tag ORDER BY id"),
        version: String::new(),
    })
}

/// One result a push monitor received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Heartbeat {
    /// Unix seconds.
    pub at: i64,
    pub status: String,
    pub message: String,
}

/// The latest heartbeats of the monitor with this push token, newest first. Read-only.
pub fn heartbeats(host: &dyn Host, db: &str, token: &str, limit: usize) -> Vec<Heartbeat> {
    let Some(conn) = host.real_path(Path::new(db)).ok().and_then(|real| open_read_only(&real)) else {
        return Vec::new();
    };
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    // Kuma writes `2026-11-26 16:55:03.123` in UTC; SQLite turns it into seconds
    conn.prepare(
        "SELECT CAST(strftime('%s', h.time) AS INTEGER), h.status, COALESCE(h.msg, '')
         FROM heartbeat h JOIN monitor m ON m.id = h.monitor_id
         WHERE m.push_token = ?1 ORDER BY h.time DESC LIMIT ?2",
    )
    .and_then(|mut s| {
        s.query_map((token, limit), |r| {
            let status: i64 = r.get(1)?;
            Ok(Heartbeat {
                at: r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                status: if status == 1 { "up" } else { "down" }.to_string(),
                message: r.get(2)?,
            })
        })
        .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

/// How long a monitor's target took to answer, since `from`: when, and how many milliseconds. `db` is
/// the database's real path.
pub fn pings(db: &Path, monitor: i64, from: i64) -> Option<Vec<(i64, f64)>> {
    let conn = open_read_only(db)?;
    let mut statement = conn
        .prepare(
            "SELECT CAST(strftime('%s', time) AS INTEGER), ping FROM heartbeat
             WHERE monitor_id = ?1 AND time > datetime(?2, 'unixepoch') AND ping IS NOT NULL ORDER BY time",
        )
        .ok()?;
    let rows = statement.query_map((monitor, from), |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
    Some(rows.flatten().collect())
}

/// The share of its looks since `from` at which a monitor was up; `None` where it never looked.
pub fn share_up(db: &Path, monitor: i64, from: i64) -> Option<f64> {
    let conn = open_read_only(db)?;
    let (up, all): (i64, i64) = conn
        .query_row(
            "SELECT IFNULL(SUM(status = 1), 0), IFNULL(SUM(status IN (0, 1)), 0) FROM heartbeat
             WHERE monitor_id = ?1 AND time > datetime(?2, 'unixepoch')",
            (monitor, from),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()?;
    #[allow(clippy::cast_precision_loss)] // looks of a day
    (all > 0).then_some(up as f64 / all as f64)
}
