//! SSH access (ARCHITECTURE.md § SSH (Records)): with `[ssh]`, the tunnel and its connector, what moi
//! keeps at Cloudflare for the name (ids from `moi.db`; Cloudflare is not asked), the settings of
//! sshd that matter, and who may log in — fingerprints and comments, never keys.

use std::path::Path;

use serde_json::{Value, json};

use super::{Collector, Ctx, Output, run_tool};
use crate::cloudflare::{pieces, tunnel};

pub(crate) struct Ssh;

fn pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');
    text
}

impl Collector for Ssh {
    fn name(&self) -> &'static str {
        "ssh"
    }

    fn collect(&self, cx: &Ctx) -> Result<Output, String> {
        let mut out = Output::default();
        let host = cx.host.as_ref();
        let Some(settings) = crate::ssh::settings_of(host, &cx.config) else { return Ok(out) };
        let mut access = json!({ "hostname": settings.hostname, "alias": settings.alias, "user": settings.user });

        // sshd's own settings, lower-cased as `sshd -T` prints them
        if let Some(effective) = run_tool(host, "sshd", &["-T"]) {
            let wanted = [
                "port",
                "passwordauthentication",
                "permitrootlogin",
                "pubkeyauthentication",
                "kbdinteractiveauthentication",
            ];
            let settings: serde_json::Map<String, Value> = effective
                .lines()
                .filter_map(|l| l.split_once(' '))
                .filter(|(key, _)| wanted.contains(&key.to_lowercase().as_str()))
                .map(|(key, value)| (key.to_lowercase(), json!(value.trim().to_lowercase())))
                .collect();
            access["sshd"] = Value::Object(settings);
        }
        let keys: Vec<Value> = crate::ssh::authorized_keys(host, &settings.user)
            .into_iter()
            .map(|(fingerprint, comment)| json!({ "fingerprint": fingerprint, "comment": comment }))
            .collect();
        access["authorized_keys"] = json!(keys);

        access["connector"] = json!({
            "unit": host.exists(Path::new(tunnel::UNIT)).then_some(tunnel::UNIT),
            "version": tunnel::PROGRAM.installed(host).then_some(tunnel::PROGRAM.version),
            "metrics": settings.metrics,
        });
        let active = run_tool(host, "systemctl", &["is-active", tunnel::SERVICE]).map(|s| s.trim().to_string());
        out.volatile(
            "ssh-connector.txt",
            format!("{} {}\n", tunnel::SERVICE, active.unwrap_or_else(|| "unknown".to_string())),
        );
        let state = crate::state::StateDir::new(cx.config.state.dir.clone());
        if let Ok(db) = state.open_db(host) {
            let kept = pieces::Pieces::load(&db);
            if let Some(id) = &kept.tunnel {
                access["tunnel"] =
                    json!({ "id": id, "name": pieces::tunnel_name(&cx.config.server.name), "account": kept.account });
            }
            if let Some(route) = kept.route(&settings.hostname) {
                access["route"] = json!({
                    "service": route.service,
                    "dns_record": route.record,
                    "access_application": route.app,
                });
            }
        }
        out.stable("ssh/access.json", pretty(&access));
        Ok(out)
    }
}
