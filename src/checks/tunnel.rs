//! The `tunnel` check: is this server's Cloudflare Tunnel connected, which every public name of moi's
//! comes in through (ARCHITECTURE.md § Cloudflare). On where moi has a domain. It changes nothing; the
//! look from outside is each public name's own monitor.

use std::time::Duration;

use super::{Check, Cx, Memory, Outcome};
use crate::cloudflare::tunnel;
use crate::config::Config;

pub(crate) struct Tunnel;

impl Check for Tunnel {
    fn name(&self) -> String {
        "tunnel".to_string()
    }

    fn timeout(&self, _config: &Config) -> Duration {
        Duration::from_secs(20)
    }

    fn interval(&self, config: &Config) -> Duration {
        config.checks.default_interval.as_duration()
    }

    fn monitor(&self, config: &Config) -> Option<String> {
        crate::monitors::check_monitor(config, "tunnel")
    }

    fn run(&self, cx: &Cx, _memory: &mut Memory) -> Outcome {
        let host = &cx.host;
        if !tunnel::there(host.as_ref()) {
            return Outcome::up("Tunnel: none on this server, no public name needs one");
        }
        if !tunnel::running(host.as_ref()) {
            return Outcome::down("Tunnel down: cloudflared not running");
        }
        match tunnel::ready(host, &tunnel::metrics(host.as_ref())) {
            Ok(0) => Outcome::down("Tunnel down: no edge connections"),
            Ok(n) => Outcome::up(format!("Tunnel up: {n} edge connections")),
            Err(error) => Outcome::down(format!("Tunnel down: metrics not answering ({error})")),
        }
    }
}
