//! The `ssh` check: is the tunnel that `ssh <server>` comes in by connected (ARCHITECTURE.md § SSH). On when `[ssh]` is present with the `cloudflare` provider. The one thing it changes, when the daemon runs it: a connector container `moi ssh up` retired that is running again is stopped again.

use std::time::Duration;

use super::{Check, Cx, Memory, Mode, Outcome};
use crate::config::Config;
use crate::host;

/// The handshake through the public name is asked for at most this often; in between, the
/// connector's own word is the check.
const PROBE_EVERY: i64 = 15 * 60;

pub(crate) struct Ssh;

impl Check for Ssh {
    fn name(&self) -> String {
        "ssh".to_string()
    }

    fn timeout(&self, _config: &Config) -> Duration {
        Duration::from_secs(40)
    }

    fn interval(&self, config: &Config) -> Duration {
        config.checks.default_interval.as_duration()
    }

    fn monitor(&self, config: &Config) -> Option<String> {
        config.ssh.monitor.clone()
    }

    fn journal_tag(&self, _config: &Config) -> String {
        "moi-check-ssh".to_string()
    }

    fn run(&self, cx: &Cx, memory: &mut Memory) -> Outcome {
        let Some(settings) = crate::ssh::settings_of(cx.host.as_ref(), &cx.config) else {
            return Outcome::down("SSH tunnel down: [ssh] has no hostname");
        };
        // a retired connector that is running again answers part of the connections from the wrong
        // `localhost`: stopped again by the daemon, said in either case
        let back = if cx.mode == Mode::Dry {
            Vec::new()
        } else {
            crate::ssh::apply::stop_retired(cx.host.as_ref(), &cx.state, &cx.docker)
        };
        let retired_running = if cx.mode == Mode::Dry { retired_running(cx) } else { Vec::new() };
        if !retired_running.is_empty() {
            return Outcome::down(format!(
                "SSH tunnel broken: the retired connector {} is running again and takes connections it cannot serve (the daemon stops it)",
                retired_running.join(", ")
            ));
        }
        let now = host::unix_seconds(cx.host.now());
        let last = memory.values.get("probed_at").and_then(|v| v.parse::<i64>().ok());
        // a run by hand always looks all the way; the daemon's runs every quarter of an hour
        let probe = cx.mode == Mode::Dry || last.is_none_or(|at| now - at >= PROBE_EVERY);
        let (up, mut message) = crate::ssh::provider(settings.provider).status(&cx.host, &settings, probe);
        if probe {
            memory.values.insert("probed_at".to_string(), now.to_string());
            // remembered, so that the runs in between keep saying what the last look found
            let failed =
                if !up && message.contains("public handshake failed") { message.clone() } else { String::new() };
            memory.values.insert("probe_failed".to_string(), failed);
        } else if up && let Some(failed) = memory.values.get("probe_failed").filter(|m| !m.is_empty()) {
            // the connector is connected, but the last look from outside did not get through
            return Outcome::down(failed.clone());
        }
        if !back.is_empty() {
            message.push_str(&format!(
                " [stopped the retired connector {} again: something had started it]",
                back.join(", ")
            ));
        }
        if up { Outcome::up(std::mem::take(&mut message)) } else { Outcome::down(message) }
    }
}

/// The retired connectors that run, without touching them (a run by hand).
fn retired_running(cx: &Cx) -> Vec<String> {
    let retired: Vec<crate::ssh::apply::Retired> = crate::ssh::apply::active(cx.host.as_ref(), &cx.state)
        .into_iter()
        .flat_map(|(_, record)| record.retired)
        .collect();
    if retired.is_empty() {
        return Vec::new();
    }
    cx.docker
        .containers(false)
        .unwrap_or_default()
        .iter()
        .filter_map(|c| {
            let name = c["Names"][0].as_str().unwrap_or_default().trim_start_matches('/');
            let id = c["Id"].as_str().unwrap_or_default();
            retired.iter().any(|r| r.id == id || r.name == name).then(|| name.to_string())
        })
        .collect()
}
