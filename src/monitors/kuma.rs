//! Uptime Kuma's socket API — the one its web UI uses; Kuma has no REST API for changing monitors.
//! Event names and payloads follow Kuma's `server/server.js` (1.23 and 2.x) and are exercised against
//! real Kuma servers in the CI integration job.

use std::sync::Arc;

use serde_json::{Value, json};

use super::inventory::{DockerHost, Inventory, KumaMonitor};
use super::socket::Session;
use crate::host::Host;

/// A test message goes out to a mail server or a push service before Kuma answers: longer than its
/// other answers take.
const TEST_POLLS: usize = 8;

/// A notification as Kuma keeps it: where alerts go.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub id: i64,
    pub name: String,
    /// Kuma's name for the kind: `smtp`, `ntfy`, `telegram`, …
    pub kind: String,
    /// Kuma's own form ticks it on every new monitor.
    pub is_default: bool,
    /// Everything Kuma keeps about it, secrets included: never printed.
    pub config: Value,
}

#[derive(Debug)]
pub struct Kuma {
    session: Session,
    /// Kuma's version (`1.23.17`, `2.0.2`), from its `info` event.
    pub version: String,
}

/// `{ok: true, …}` or the server's message.
fn ok(what: &str, answer: Value) -> Result<Value, String> {
    if answer["ok"].as_bool() == Some(true) {
        Ok(answer)
    } else {
        let message = answer["msg"].as_str().map_or_else(|| answer.to_string(), str::to_string);
        Err(format!("{what}: {message}"))
    }
}

impl Kuma {
    /// Connect without logging in.
    pub fn connect(host: &Arc<dyn Host>, url: &str) -> Result<Self, String> {
        let mut session = Session::connect(host, url).map_err(|e| format!("cannot reach Uptime Kuma at {url}: {e}"))?;
        // Kuma 2 listens for nothing until it has sent `info` (`await sendInfo(socket)` comes first
        // in its `connection` handler), and socket.io drops an event nobody listens for: one asked
        // earlier is never answered. Kuma 1.23 sends it too.
        session.event("info").map_err(|e| format!("Uptime Kuma at {url} did not greet moi: {e}"))?;
        Ok(Self { session, version: String::new() })
    }

    /// Whether this Kuma has no user yet (a fresh install waiting for its setup page).
    pub fn needs_setup(&mut self) -> Result<bool, String> {
        Ok(self.session.emit("needSetup", &[])?.as_bool().unwrap_or(false))
    }

    /// Create the first user of a fresh Kuma.
    pub fn setup(&mut self, username: &str, password: &str) -> Result<(), String> {
        ok("setup", self.session.emit("setup", &[json!(username), json!(password)])?).map(|_| ())
    }

    /// Log in and wait for the lists Kuma sends afterwards.
    pub fn login(&mut self, username: &str, password: &str) -> Result<(), String> {
        // Kuma also sends `info` before the login, without its version: only the one after counts
        self.session.forget("info");
        let answer =
            self.session.emit("login", &[json!({ "username": username, "password": password, "token": "" })])?;
        if answer["tokenRequired"].as_bool() == Some(true) {
            return Err("this Uptime Kuma user has two-factor authentication, which moi cannot answer: give moi a user of its own without 2FA".to_string());
        }
        ok("login failed", answer)?;
        self.session.event("monitorList")?;
        self.version = self.session.event("info")?["version"].as_str().unwrap_or_default().to_string();
        Ok(())
    }

    fn major(&self) -> u32 {
        self.version.split('.').next().and_then(|v| v.parse().ok()).unwrap_or(1)
    }

    /// What Kuma has, as it says itself (the same shape the read-only inventory has).
    pub fn inventory(&mut self) -> Result<Inventory, String> {
        let list = self.session.event("monitorList")?;
        let listed = self.session.event("notificationList")?;
        let notifications: Vec<(i64, String)> = listed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| Some((n["id"].as_i64()?, n["name"].as_str()?.to_string())))
            .collect();
        let kinds = listed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                let config: Value = serde_json::from_str(n["config"].as_str()?).ok()?;
                Some((n["name"].as_str()?.to_string(), config["type"].as_str()?.to_string()))
            })
            .collect();
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        let mut monitors: Vec<KumaMonitor> = list
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, m)| KumaMonitor {
                id: m["id"].as_i64().unwrap_or_default(),
                name: text(&m["name"]).unwrap_or_default(),
                kind: text(&m["type"]).unwrap_or_default(),
                // 1.23 says true/false, older builds 1/0
                active: m["active"].as_bool().unwrap_or_else(|| m["active"].as_i64() != Some(0)),
                interval: m["interval"].as_i64(),
                retries: m["maxretries"].as_i64(),
                push_token: text(&m["pushToken"]),
                docker_container: text(&m["docker_container"]),
                docker_host: m["docker_host"].as_i64().filter(|id| *id != 0),
                url: text(&m["url"]),
                parent: m["parent"].as_i64().filter(|id| *id != 0),
                hostname: text(&m["hostname"]),
                port: m["port"].as_i64().filter(|p| *p != 0),
                dns_server: text(&m["dns_resolve_server"]),
                dns_type: text(&m["dns_resolve_type"]),
                description: text(&m["description"]),
                headers: text(&m["headers"]),
                tags: m["tags"].as_array().into_iter().flatten().filter_map(|t| text(&t["name"])).collect(),
                notifications: m["notificationIDList"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, on)| on.as_bool() == Some(true))
                    .filter_map(|(id, _)| {
                        notifications.iter().find(|(nid, _)| nid.to_string() == *id).map(|(_, name)| name.clone())
                    })
                    .collect(),
                last_status: None,
                last_beat: None,
            })
            .collect();
        monitors.sort_by_key(|m| m.id);
        // sent after every login since Kuma 1.18; an older one simply has none
        let docker_hosts = self
            .session
            .event_within("dockerHostList", 2)
            .unwrap_or_default()
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| {
                Some(DockerHost {
                    id: h["id"].as_i64()?,
                    name: text(&h["name"]).unwrap_or_default(),
                    daemon: text(&h["dockerDaemon"]).unwrap_or_default(),
                })
            })
            .collect();
        let tags = self.tags()?;
        Ok(Inventory { db: String::new(), monitors, notifications, kinds, tags, docker_hosts })
    }

    /// Every monitor as Kuma itself describes it (the `monitorList` it sent after the login).
    pub fn monitor_list(&mut self) -> Result<Value, String> {
        self.session.event("monitorList")
    }

    /// Ask Kuma for its monitors again: what it has now, not what it had at the login (a 2.x Kuma
    /// sends only what changed afterwards).
    pub fn refresh(&mut self) -> Result<Inventory, String> {
        self.session.forget("monitorList");
        ok("cannot list the monitors", self.session.emit("getMonitorList", &[])?)?;
        self.inventory()
    }

    pub fn tags(&mut self) -> Result<Vec<(i64, String)>, String> {
        let answer = ok("cannot list tags", self.session.emit("getTags", &[])?)?;
        Ok(answer["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| Some((t["id"].as_i64()?, t["name"].as_str()?.to_string())))
            .collect())
    }

    pub fn add_tag(&mut self, name: &str, color: &str) -> Result<i64, String> {
        let answer =
            ok("cannot create the tag", self.session.emit("addTag", &[json!({ "name": name, "color": color })])?)?;
        answer["tag"]["id"].as_i64().ok_or_else(|| "Kuma created the tag without telling its id".to_string())
    }

    pub fn tag_monitor(&mut self, tag: i64, monitor: i64) -> Result<(), String> {
        ok("cannot tag the monitor", self.session.emit("addMonitorTag", &[json!(tag), json!(monitor), json!("")])?)
            .map(|_| ())
    }

    pub fn untag_monitor(&mut self, tag: i64, monitor: i64) -> Result<(), String> {
        ok(
            "cannot take the tag off the monitor",
            self.session.emit("deleteMonitorTag", &[json!(tag), json!(monitor), json!("")])?,
        )
        .map(|_| ())
    }

    /// Register a Docker daemon Kuma can ask about containers; returns its id.
    pub fn add_docker_host(&mut self, name: &str, daemon: &str) -> Result<i64, String> {
        let host = json!({ "name": name, "dockerType": if daemon.starts_with('/') { "socket" } else { "tcp" }, "dockerDaemon": daemon });
        let answer = ok("cannot add the docker host", self.session.emit("addDockerHost", &[host, Value::Null])?)?;
        answer["id"].as_i64().ok_or_else(|| "Kuma added the docker host without telling its id".to_string())
    }

    /// Create a monitor from the fields that matter; returns its id. Everything else gets the value
    /// Kuma's own form would send.
    pub fn add_monitor(&mut self, fields: Value) -> Result<i64, String> {
        let mut monitor = json!({
            "retryInterval": 60,
            "resendInterval": 0,
            "maxretries": 1,
            "upsideDown": false,
            "notificationIDList": {},
            "accepted_statuscodes": ["200-299"],
            "kafkaProducerBrokers": [],
            "kafkaProducerSaslOptions": { "mechanism": "None" },
        });
        if self.major() >= 2 {
            // columns that only exist in 2.x (an unknown key is an SQL error in 1.x)
            monitor["conditions"] = json!([]);
            monitor["rabbitmqNodes"] = json!([]);
        }
        for (key, value) in fields.as_object().into_iter().flatten() {
            monitor[key] = value.clone();
        }
        let name = monitor["name"].as_str().unwrap_or_default().to_string();
        let answer = ok(&format!("cannot create monitor \"{name}\""), self.session.emit("add", &[monitor])?)?;
        answer["monitorID"].as_i64().ok_or_else(|| "Kuma created the monitor without telling its id".to_string())
    }

    /// A monitor exactly as Kuma's edit form gets it.
    pub fn monitor(&mut self, id: i64) -> Result<Value, String> {
        Ok(ok("cannot read the monitor", self.session.emit("getMonitor", &[json!(id)])?)?["monitor"].clone())
    }

    /// Save a monitor read with [`Kuma::monitor`] and changed.
    pub fn edit_monitor(&mut self, monitor: &Value) -> Result<(), String> {
        ok("cannot change the monitor", self.session.emit("editMonitor", std::slice::from_ref(monitor))?).map(|_| ())
    }

    pub fn pause(&mut self, id: i64) -> Result<(), String> {
        ok("cannot pause the monitor", self.session.emit("pauseMonitor", &[json!(id)])?).map(|_| ())
    }

    pub fn resume(&mut self, id: i64) -> Result<(), String> {
        ok("cannot resume the monitor", self.session.emit("resumeMonitor", &[json!(id)])?).map(|_| ())
    }

    pub fn delete(&mut self, id: i64) -> Result<(), String> {
        ok("cannot delete the monitor", self.session.emit("deleteMonitor", &[json!(id)])?).map(|_| ())
    }

    /// Delete a notification; its monitors lose it, nothing else changes.
    pub fn delete_notification(&mut self, id: i64) -> Result<(), String> {
        self.session.forget("notificationList");
        ok("cannot delete the notification", self.session.emit("deleteNotification", &[json!(id)])?).map(|_| ())
    }

    /// Delete a status page with its groups; the monitors on it stay.
    pub fn delete_status_page(&mut self, slug: &str) -> Result<(), String> {
        ok("cannot delete the status page", self.session.emit("deleteStatusPage", &[json!(slug)])?).map(|_| ())
    }

    /// Every notification Kuma has, as it describes them itself (the list it sends after a login and
    /// after every change of one).
    pub fn notifications(&mut self) -> Result<Vec<Notification>, String> {
        Ok(self
            .session
            .event("notificationList")?
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                // the settings are a JSON text inside the list
                let config: Value = n["config"].as_str().and_then(|text| serde_json::from_str(text).ok())?;
                Some(Notification {
                    id: n["id"].as_i64()?,
                    name: n["name"].as_str()?.to_string(),
                    kind: config["type"].as_str().unwrap_or_default().to_string(),
                    is_default: n["isDefault"].as_bool().unwrap_or_else(|| n["isDefault"].as_i64() == Some(1)),
                    config,
                })
            })
            .collect())
    }

    /// Save a notification: a new one, or with `id` the one that is there. Returns its id.
    pub fn save_notification(&mut self, settings: &Value, id: Option<i64>) -> Result<i64, String> {
        self.session.forget("notificationList");
        let answer = ok(
            "cannot save the notification",
            self.session.emit("addNotification", &[settings.clone(), id.map_or(Value::Null, |id| json!(id))])?,
        )?;
        answer["id"].as_i64().ok_or_else(|| "Kuma saved the notification without telling its id".to_string())
    }

    /// Have Kuma send its test message through a notification with these settings (saved or not).
    /// `Err` is what the mail server or the push service answered.
    pub fn test_notification(&mut self, settings: &Value) -> Result<(), String> {
        let answer = self.session.emit_within("testNotification", std::slice::from_ref(settings), TEST_POLLS)?;
        if answer["ok"].as_bool() == Some(true) {
            Ok(())
        } else {
            Err(answer["msg"].as_str().map_or_else(|| answer.to_string(), str::to_string))
        }
    }

    /// The status page with this slug, as Kuma's own editor gets it; `None` when there is none.
    pub fn status_page(&mut self, slug: &str) -> Result<Option<Value>, String> {
        let answer = self.session.emit("getStatusPage", &[json!(slug)])?;
        Ok((answer["ok"].as_bool() == Some(true)).then(|| answer["config"].clone()))
    }

    /// Make an empty status page.
    pub fn add_status_page(&mut self, title: &str, slug: &str) -> Result<(), String> {
        ok("cannot make the status page", self.session.emit("addStatusPage", &[json!(title), json!(slug)])?).map(|_| ())
    }

    /// Save a status page as Kuma's editor does: its settings, its icon and its groups of monitors.
    pub fn save_status_page(&mut self, slug: &str, settings: &Value, groups: &Value) -> Result<(), String> {
        let icon = settings["icon"].as_str().unwrap_or("/icon.svg");
        ok(
            "cannot save the status page",
            self.session.emit("saveStatusPage", &[json!(slug), settings.clone(), json!(icon), groups.clone()])?,
        )
        .map(|_| ())
    }
}
