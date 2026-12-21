//! Carrying out a plan: through Kuma's socket API everything that changes Kuma, and in `moi.db` what
//! moi remembers of it. A step that fails is reported and does not stop the others.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use super::kuma::Kuma;
use super::{Action, Desired, Inventory, Kind, MANUAL_TAG, Plan, Step, TAG};
use crate::config::Config;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Host};
use crate::state::StateDir;
use crate::state::db::Db;

/// A step that could not be carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub monitor: String,
    pub error: String,
}

/// What applying a plan did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub created: usize,
    pub updated: usize,
    pub paused: usize,
    pub resumed: usize,
    pub deleted: usize,
    pub replaced: usize,
    pub manual: usize,
    pub failed: Vec<Failure>,
}

impl Report {
    /// `4 updated, 36 created` — or that there was nothing to do.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = [
            (self.created, "created"),
            (self.updated, "updated"),
            (self.paused, "paused"),
            (self.resumed, "resumed"),
            (self.deleted, "deleted"),
            (self.replaced, "replaced"),
            (self.manual, "kept as yours"),
            (self.failed.len(), "failed"),
        ]
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
        if parts.is_empty() {
            "nothing to do: every monitor of moi's is as moi wants it".to_string()
        } else {
            parts.join(", ")
        }
    }
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

/// Remember which monitor is an owner's, and its push token. Whether moi paused it stays as it is.
pub fn bind(db: &Db, owner: &str, id: i64, token: Option<&str>, now: i64) -> Result<(), Error> {
    db.conn()
        .execute(
            "INSERT INTO monitor_bindings (owner, kuma_id, push_token, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(owner) DO UPDATE SET kuma_id = excluded.kuma_id, push_token = excluded.push_token, updated_at = excluded.updated_at",
            (owner, id, token, now),
        )
        .map(|_| ())
        .map_err(db_err)
}

pub fn unbind(db: &Db, owner: &str) -> Result<(), Error> {
    db.conn().execute("DELETE FROM monitor_bindings WHERE owner = ?1", [owner]).map(|_| ()).map_err(db_err)
}

/// Write down that moi paused an owner's monitor, or that it no longer has.
fn paused_by_moi(db: &Db, owner: &str, paused: bool) -> Result<(), Error> {
    db.conn()
        .execute("UPDATE monitor_bindings SET paused_by_moi = ?2 WHERE owner = ?1", (owner, i64::from(paused)))
        .map(|_| ())
        .map_err(db_err)
}

/// What changing monitors needs from Kuma, looked up or created once.
struct Context<'a> {
    host: &'a Arc<dyn Host>,
    config: &'a Config,
    state: &'a StateDir,
    db: &'a Db,
    inventory: &'a Inventory,
    /// Tags moi made in this run, by name.
    tags: Vec<(i64, String)>,
    group: Option<i64>,
}

/// When moi last made Kuma start each push monitor again (an edit, a pause, a resume), by monitor id.
const RESTARTED: &str = "kuma.restarted";

/// How long after a monitor's interval moi still waits, for Kuma's timer to have run.
const AFTER_INTERVAL: i64 = 2;

/// The starts of push monitors moi caused within the last day, by monitor id.
fn restarts(db: &Db, now: i64) -> std::collections::BTreeMap<String, i64> {
    let kept: std::collections::BTreeMap<String, i64> =
        db.setting(RESTARTED).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    kept.into_iter().filter(|(_, at)| now - at < 86_400).collect()
}

/// Before anything that makes a Kuma 1.x start a push monitor again (an edit, a pause, a resume): wait
/// until the monitor's interval has passed since its last start. 6G of QA pass 6: "Server Storage" was
/// renamed and given its name back within minutes; Kuma's database had one monitor, but at the next
/// missed report two "No heartbeat" beats came 1 ms apart and an email "QA6 Storage is Down". Kuma
/// 1.23's `Monitor.start` arms a push monitor's first look with a timer its `stop()` does not clear
/// (it is never kept in `heartbeatInterval`), so a monitor stopped within its interval of its start
/// lives on inside Kuma with the name it had, and alerts once when a report is late. Tried on Kuma
/// 1.23.17: two edits 3 s apart leave the copy; a pause and a resume after each edit leave three; two
/// edits an interval apart leave none. Kuma 2.5.13 leaves none either way, so nothing waits there. The
/// last start is moi's own last change of the monitor, or the start of Kuma's container on this
/// server, whichever is later.
fn wait_for_its_start(host: &Arc<dyn Host>, db: &Db, kuma: &Kuma, id: i64, name: &str, kind: &str, interval: i64) {
    if !kuma.before_2() || kind != "push" || interval <= 0 {
        return;
    }
    let now = host::unix_seconds(host.now());
    let own = restarts(db, now).get(&id.to_string()).copied();
    let kumas = Docker::new(Arc::clone(host))
        .containers_inspect()
        .unwrap_or_default()
        .iter()
        .filter(|c| c["Config"]["Image"].as_str().is_some_and(|image| image.contains("uptime-kuma")))
        .filter_map(|c| c["State"]["StartedAt"].as_str().and_then(host::parse_rfc3339).map(host::unix_seconds))
        .max();
    let Some(started) = own.max(kumas) else { return };
    let wait = started + interval + AFTER_INTERVAL - now;
    if wait <= 0 || wait > interval + AFTER_INTERVAL {
        return;
    }
    let wait = Duration::from_secs(u64::try_from(wait).unwrap_or(0));
    let task = crate::ui::current()
        .task(&format!("waiting before changing the monitor \"{name}\""))
        .explain("this Uptime Kuma (before 2.0) started the monitor less than its interval ago: changed before the interval has passed, it keeps a second copy inside that alerts under the old name")
        .expect(wait);
    host.sleep(wait);
    task.end(true, "");
}

/// moi made Kuma start this push monitor again just now.
fn note_restart(host: &Arc<dyn Host>, db: &Db, kuma: &Kuma, id: i64, kind: &str) {
    if !kuma.before_2() || kind != "push" {
        return;
    }
    let now = host::unix_seconds(host.now());
    // the daemon's sync and one at a prompt are two processes
    db.change_json(RESTARTED, |kept: &mut std::collections::BTreeMap<String, i64>| {
        kept.retain(|_, at| now - *at < 86_400);
        kept.insert(id.to_string(), now);
    });
}

/// The fields of Kuma's that say how a public name is asked (ARCHITECTURE.md § Routes, The monitor).
fn web_fields(web: &super::Web) -> Vec<(&'static str, Value)> {
    let mut fields = vec![
        ("retryInterval", json!(web.retry)),
        ("timeout", json!(web.timeout)),
        ("accepted_statuscodes", json!(["200-299"])),
        ("expiryNotification", json!(true)),
    ];
    if let Some(keyword) = &web.keyword {
        fields.push(("keyword", json!(keyword)));
    }
    fields.push(("headers", web.headers.as_ref().map_or(Value::Null, |h| json!(h))));
    fields
}
impl Context<'_> {
    /// The id of a tag, made when Kuma has none of that name.
    fn tag(&mut self, kuma: &mut Kuma, name: &str, colour: &str) -> Result<i64, String> {
        if let Some((id, _)) = self.inventory.tags.iter().chain(&self.tags).find(|(_, have)| have == name) {
            return Ok(*id);
        }
        let id = kuma.add_tag(name, colour)?;
        self.tags.push((id, name.to_string()));
        Ok(id)
    }

    /// The group monitor created monitors go into, if one is configured.
    fn group(&mut self, kuma: &mut Kuma) -> Result<Option<i64>, String> {
        let name = &self.config.monitors.kuma.group;
        if name.is_empty() {
            return Ok(None);
        }
        if self.group.is_none() {
            let existing = self.inventory.monitors.iter().find(|m| m.kind == "group" && m.name == *name).map(|m| m.id);
            self.group = Some(match existing {
                Some(id) => id,
                None => kuma.add_monitor(json!({ "type": "group", "name": name, "interval": 60 }))?,
            });
        }
        Ok(self.group)
    }

    /// The notifications `monitors.kuma.notifications` names, as Kuma's forms send them; `None` when
    /// the list is empty, which means: as they are.
    fn notifications(&self) -> Option<Value> {
        let wanted = &self.config.monitors.kuma.notifications;
        if wanted.is_empty() {
            return None;
        }
        let list: serde_json::Map<String, Value> = self
            .inventory
            .notifications
            .iter()
            .filter(|(_, name)| wanted.contains(name))
            .map(|(id, _)| (id.to_string(), json!(true)))
            .collect();
        Some(Value::Object(list))
    }

    /// The push token of a new push monitor: the one moi remembers for this owner when no monitor has
    /// it (the owner deleted the monitor: whatever pushes to it goes on pushing to the new one), else
    /// a new one.
    fn push_token(&self, owner: &str) -> Result<String, String> {
        let remembered = super::bindings(self.db)
            .ok()
            .and_then(|all| all.into_iter().find(|b| b.owner == owner))
            .and_then(|b| b.push_token)
            .filter(|token| !self.inventory.monitors.iter().any(|m| m.push_token.as_deref() == Some(token)));
        match remembered {
            Some(token) => Ok(token),
            None => self.new_push_token(),
        }
    }

    /// A new push token: 32 letters and digits, like the ones Kuma's own form makes.
    fn new_push_token(&self) -> Result<String, String> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let random = self.host.random_bytes(48).map_err(|e| format!("no randomness for a push token: {e}"))?;
        // bytes that would favour the first letters of the alphabet are skipped
        let limit = u8::try_from(256 - 256 % ALPHABET.len()).unwrap_or(u8::MAX);
        let token: String = random
            .iter()
            .filter(|b| **b < limit)
            .take(32)
            .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
            .collect();
        if token.len() == 32 { Ok(token) } else { Err("not enough randomness for a push token".to_string()) }
    }

    /// Create the monitor with its tag and remember it. While it is being made that is written down,
    /// so that a run after a lost answer finishes this monitor instead of making a second.
    fn create(&mut self, kuma: &mut Kuma, want: &Desired, now: i64) -> Result<(), String> {
        let mut fields = json!({
            "type": want.kind.as_str(),
            "name": want.name,
            "interval": want.interval,
            "maxretries": want.retries,
            "retryInterval": want.retry_interval,
            "resendInterval": super::RESEND,
            "notificationIDList": self.notifications().unwrap_or_else(|| json!({})),
            "description": super::description(&want.owner),
        });
        if let Some(group) = self.group(kuma)? {
            fields["parent"] = json!(group);
        }
        let token = match want.kind {
            Kind::Push => {
                let token = self.push_token(&want.owner)?;
                fields["pushToken"] = json!(token);
                Some(token)
            }
            Kind::Http | Kind::Keyword => {
                fields["url"] = json!(want.url);
                fields["method"] = json!("GET");
                if let Some(web) = &want.web {
                    for (key, value) in web_fields(web) {
                        fields[key] = value;
                    }
                }
                None
            }
            Kind::Dns => {
                fields["hostname"] = json!(want.hostname);
                fields["dns_resolve_server"] = json!(want.dns_server);
                fields["dns_resolve_type"] = json!("A");
                fields["port"] = json!(53);
                None
            }
        };
        if !matches!(want.kind, Kind::Http | Kind::Keyword) {
            fields["url"] = json!(super::NO_ADDRESS);
        }
        let tag = self.tag(kuma, TAG, "#4B5563")?;
        let mark = format!("{}{}", super::CREATING, want.owner);
        self.db.set_setting(&mark, &now.to_string());
        let id = kuma.add_monitor(fields)?;
        note_restart(self.host, self.db, kuma, id, want.kind.as_str());
        self.finish(kuma, &want.owner, id, token.as_deref(), tag, now)
    }

    /// The tag is what makes the monitor moi's; with it on, the monitor is remembered.
    fn finish(
        &mut self,
        kuma: &mut Kuma,
        owner: &str,
        id: i64,
        token: Option<&str>,
        tag: i64,
        now: i64,
    ) -> Result<(), String> {
        kuma.tag_monitor(tag, id)?;
        bind(self.db, owner, id, token, now).map_err(|e| e.to_string())?;
        self.db.unset_setting(&format!("{}{owner}", super::CREATING));
        Ok(())
    }

    /// Put every setting moi keeps right, in the monitor as Kuma has it: nothing else of it changes.
    fn update(&mut self, kuma: &mut Kuma, id: i64, want: &Desired) -> Result<(), String> {
        let mut monitor = kuma.monitor(id)?;
        // a monitor that becomes a push monitor gets its token, and moi remembers it
        let mut token = None;
        if want.kind == Kind::Push && monitor["pushToken"].as_str().is_none_or(str::is_empty) {
            let made = self.push_token(&want.owner)?;
            monitor["pushToken"] = json!(made);
            token = Some(made);
        }
        let no_address = monitor["url"].as_str().is_none_or(str::is_empty);
        let mut set = |key: &str, value: Value| {
            if monitor[key] != value {
                monitor[key] = value;
            }
        };
        set("type", json!(want.kind.as_str()));
        set("name", json!(want.name));
        set("interval", json!(want.interval));
        set("maxretries", json!(want.retries));
        set("retryInterval", json!(want.retry_interval));
        set("resendInterval", json!(super::RESEND));
        match want.kind {
            Kind::Push | Kind::Dns if no_address => {
                set("url", json!(super::NO_ADDRESS));
            }
            _ => {}
        }
        match want.kind {
            Kind::Push => {}
            Kind::Http | Kind::Keyword => {
                set("url", json!(want.url));
                for (key, value) in want.web.iter().flat_map(web_fields) {
                    set(key, value);
                }
            }
            Kind::Dns => {
                set("hostname", json!(want.hostname));
                set("dns_resolve_server", json!(want.dns_server));
                set("dns_resolve_type", json!("A"));
                set("port", json!(53));
            }
        }
        if let Some(notifications) = self.notifications() {
            set("notificationIDList", notifications);
        }
        // an edit makes Kuma start the monitor again (one that is paused stays stopped)
        let (kind, interval) = (want.kind.as_str(), i64::try_from(want.interval).unwrap_or(0));
        let was = self.inventory.by_id(id);
        let runs = monitor["active"].as_bool().or_else(|| monitor["active"].as_i64().map(|a| a != 0)).unwrap_or(true);
        if runs {
            let before = was.and_then(|m| m.interval).unwrap_or(interval).max(interval);
            wait_for_its_start(self.host, self.db, kuma, id, &want.name, kind, before);
        }
        kuma.edit_monitor(&monitor)?;
        if runs {
            note_restart(self.host, self.db, kuma, id, kind);
        }
        if let Some(token) = token {
            let now = host::unix_seconds(self.host.now());
            bind(self.db, &want.owner, id, Some(&token), now).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The whole description of a monitor that is about to be deleted, and a summary of its
    /// heartbeats, into `archive/kuma/`. Without the copy nothing is deleted.
    fn archive(&mut self, kuma: &mut Kuma, step: &Step, id: i64, now: i64) -> Result<std::path::PathBuf, String> {
        let host = self.host.as_ref();
        let copy = json!({
            "monitor": kuma.monitor(id)?,
            "heartbeats": if self.inventory.db.is_empty() { Value::Null } else { heartbeats(host, &self.inventory.db, id) },
            "why": if step.action == Action::Delete {
                format!("deleted by moi: {}", step.why)
            } else {
                format!("replaced by moi's monitor for {}", step.owner)
            },
            "archived_at": host::format_rfc3339(host.now()),
        });
        let path = archive_path(self.state, now, id, &step.monitor);
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        host.create_dir_all(&dir, 0o700)
            .and_then(|()| host.write(&path, serde_json::to_string_pretty(&copy).unwrap_or_default().as_bytes(), 0o600))
            .map_err(|e| format!("not deleted: its copy {} cannot be written: {e}", path.display()))?;
        Ok(path)
    }
}

/// Where a deleted monitor's copy goes: `archive/kuma/<time>-<id>-<name>.json`.
pub fn archive_path(state: &StateDir, now: i64, id: i64, name: &str) -> std::path::PathBuf {
    let safe: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    state.archive().join("kuma").join(format!("{now}-{id}-{safe}.json"))
}

/// Count, first and last heartbeat and how many were up, from Kuma's own database (read-only).
fn heartbeats(host: &dyn Host, db: &str, id: i64) -> Value {
    let Some(conn) = host.real_path(Path::new(db)).ok().and_then(|p| super::inventory::open_read_only(&p)) else {
        return Value::Null;
    };
    conn.query_row(
        "SELECT COUNT(*), MIN(time), MAX(time), SUM(CASE WHEN status = 1 THEN 1 ELSE 0 END) FROM heartbeat WHERE monitor_id = ?1",
        [id],
        |r| {
            Ok(json!({
                "count": r.get::<_, i64>(0)?,
                "first": r.get::<_, Option<String>>(1)?,
                "last": r.get::<_, Option<String>>(2)?,
                "up": r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            }))
        },
    )
    .unwrap_or(Value::Null)
}

/// The setting that says the one-time export of Kuma's monitors was written.
const EXPORTED: &str = "monitors.exported";

/// Before the first sync that changes Kuma on this server: every monitor as Kuma describes it, into
/// `archive/kuma/export-<time>.json`. Once per server.
pub fn export_once(host: &dyn Host, state: &StateDir, db: &Db, kuma: &mut Kuma) -> Result<(), String> {
    if db.setting(EXPORTED).is_some() {
        return Ok(());
    }
    let now = host::unix_seconds(host.now());
    let list = kuma.monitor_list()?;
    let dir = state.archive().join("kuma");
    let path = dir.join(format!("export-{now}.json"));
    host.create_dir_all(&dir, 0o700).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(&list).unwrap_or_default();
    host.write(&path, text.as_bytes(), 0o600).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    db.set_setting(EXPORTED, &path.display().to_string());
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("the copy {}", path.display()),
            "before moi's first change to Uptime Kuma on this server, every monitor there is copied as it is",
        )
        .before("none: moi had copied no monitors of this server's Uptime Kuma")
        .after(format!(
            "{} monitors, as Uptime Kuma describes them",
            list.as_array().map(Vec::len).or_else(|| list.as_object().map(serde_json::Map::len)).unwrap_or(0)
        ))
        .undo("none needed: a copy changes nothing; it stays in the archive to put a monitor back from"),
    );
    Ok(())
}

/// Give a monitor to its owner: moi's tag goes, `manual` comes, and moi forgets it.
pub fn hand_over(kuma: &mut Kuma, db: &Db, inventory: &Inventory, id: i64, owner: Option<&str>) -> Result<(), String> {
    let tag = |name: &str| inventory.tags.iter().find(|(_, have)| have == name).map(|(id, _)| *id);
    let manual = match tag(MANUAL_TAG) {
        Some(id) => id,
        None => kuma.add_tag(MANUAL_TAG, MANUAL_COLOUR)?,
    };
    kuma.tag_monitor(manual, id)?;
    if let Some(moi) = tag(TAG) {
        kuma.untag_monitor(moi, id)?;
    }
    // a copy was never remembered: only the monitor moi used is forgotten
    if let Some(owner) = owner {
        unbind(db, owner).map_err(|e| e.to_string())?;
        super::absent::forget(db, owner);
    }
    Ok(())
}

/// The way back: `manual` goes, and with an owner key in the description moi's tag comes.
pub fn take_back(kuma: &mut Kuma, inventory: &Inventory, id: i64, moi_s: bool) -> Result<(), String> {
    let tag = |name: &str| inventory.tags.iter().find(|(_, have)| have == name).map(|(id, _)| *id);
    if moi_s {
        let moi = match tag(TAG) {
            Some(id) => id,
            None => kuma.add_tag(TAG, "#4B5563")?,
        };
        let tagged = inventory.by_id(id).is_some_and(|m| m.tags.iter().any(|t| t == TAG));
        if !tagged {
            kuma.tag_monitor(moi, id)?;
        }
    }
    match tag(MANUAL_TAG) {
        Some(manual) => kuma.untag_monitor(manual, id),
        None => Ok(()),
    }
}

const MANUAL_COLOUR: &str = "#9CA3AF";

/// Carry out a plan made from `inventory`.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    kuma: &mut Kuma,
    plan: &Plan,
    inventory: &Inventory,
) -> Result<Report, Error> {
    let now = host::unix_seconds(host.now());
    let mut cx = Context { host, config, state, db, inventory, tags: Vec::new(), group: None };
    let mut report = Report::default();
    for step in &plan.steps {
        let owner = step.owner.as_str();
        let mut copy: Option<String> = None;
        let outcome: Result<(), String> = (|| {
            match (step.action, step.kuma_id, &step.desired) {
                // made before, never tagged: the tag and the binding are what is missing
                (Action::Create, Some(id), _) => {
                    let tag = cx.tag(kuma, TAG, "#4B5563")?;
                    let token = inventory.by_id(id).and_then(|m| m.push_token.clone());
                    cx.finish(kuma, owner, id, token.as_deref(), tag, now)?;
                    report.created += 1;
                }
                (Action::Create, None, Some(want)) => {
                    cx.create(kuma, want, now)?;
                    // the name moi gave: another name there later was given by hand
                    super::names::given(db, owner, &want.name);
                    report.created += 1;
                }
                (Action::Update, Some(id), Some(want)) => {
                    cx.update(kuma, id, want)?;
                    super::names::given(db, owner, &want.name);
                    report.updated += 1;
                }
                (Action::Pause, Some(id), _) => {
                    if let Some(m) = inventory.by_id(id) {
                        wait_for_its_start(host, db, kuma, id, &m.name, &m.kind, m.interval.unwrap_or(0));
                    }
                    kuma.pause(id)?;
                    paused_by_moi(db, owner, true).map_err(|e| e.to_string())?;
                    report.paused += 1;
                }
                (Action::Resume, Some(id), _) => {
                    // (a paused monitor has no timer: nothing to wait for, but its start is noted)
                    kuma.resume(id)?;
                    if let Some(m) = inventory.by_id(id) {
                        note_restart(host, db, kuma, id, &m.kind);
                    }
                    // whatever Kuma shows afterwards (a paused group keeps it inactive), moi's pause is over
                    paused_by_moi(db, owner, false).map_err(|e| e.to_string())?;
                    report.resumed += 1;
                }
                (Action::Delete, Some(id), _) => {
                    // its settings are kept in the archive first, whatever it watched: a kind moi no
                    // longer makes, or what has been gone for seven days (§ Cleanup, Every day)
                    copy = Some(cx.archive(kuma, step, id, now)?.display().to_string());
                    kuma.delete(id)?;
                    unbind(db, owner).map_err(|e| e.to_string())?;
                    super::absent::forget(db, owner);
                    super::names::forget(db, owner);
                    report.deleted += 1;
                }
                (Action::Replace, Some(id), want) => {
                    copy = Some(cx.archive(kuma, step, id, now)?.display().to_string());
                    if let Some(want) = want {
                        cx.create(kuma, want, now)?;
                    }
                    kuma.delete(id)?;
                    report.replaced += 1;
                }
                (Action::Manual, Some(id), _) => {
                    let tag = cx.tag(kuma, MANUAL_TAG, MANUAL_COLOUR)?;
                    kuma.tag_monitor(tag, id)?;
                    report.manual += 1;
                }
                _ => return Ok(()),
            }
            // shown as it happens, at the end of the run and in `moi log`, also when the daemon did it
            let mut change = step.change();
            if let Some(copy) = copy.as_ref().filter(|_| step.action == Action::Delete) {
                change = change.copy(copy.clone());
            } else if let Some(copy) = &copy {
                // the monitor somebody made comes back from its copy (without its history)
                change = change
                    .copy(copy.clone())
                    .undo(crate::undo::command(crate::undo::Action::KumaMonitorBack { copy: copy.clone() }));
            }
            crate::talk::changed(host.as_ref(), change);
            Ok(())
        })();
        if let Err(error) = outcome {
            report.failed.push(Failure { monitor: step.monitor.clone(), error });
        }
    }
    Ok(report)
}
