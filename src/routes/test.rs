//! `moi route test <name>`: follow a name from outside to its container and say where it stops. A
//! public name is asked as a visitor asks it (DNS, Cloudflare, the tunnel, Access), then the proxy
//! on this machine, then the container itself; a name on the LAN from the proxy on
//! (ARCHITECTURE.md § Routes, Seeing it).

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::{Cx, Entry, Opened, Who};
use crate::docker::Docker;
use crate::net::{Client, Response};
use crate::proxy::To;

/// One station on the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stage {
    pub name: &'static str,
    /// `None`: not reached, because an earlier one stopped.
    pub ok: Option<bool>,
    pub said: String,
}

/// The way of a name, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Way {
    pub name: String,
    pub stages: Vec<Stage>,
}

impl Way {
    pub fn ok(&self) -> bool {
        self.stages.iter().all(|s| s.ok == Some(true))
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for stage in &self.stages {
            let mark = match stage.ok {
                Some(true) => "✓",
                Some(false) => "✗",
                None => "·",
            };
            let _ = writeln!(out, "  {mark} {:<10} {}", stage.name, stage.said);
        }
        match self.stages.iter().find(|s| s.ok == Some(false)) {
            Some(stage) => {
                let _ = writeln!(out, "{} stops at: {}", self.name, stage.name);
            }
            None => {
                let _ = writeln!(out, "{} works all the way", self.name);
            }
        }
        out
    }
}

fn from_cloudflare(answer: &Response) -> bool {
    answer.header("cf-ray").is_some() || answer.header("server").is_some_and(|s| s.eq_ignore_ascii_case("cloudflare"))
}

fn to_access(answer: &Response) -> bool {
    (300..400).contains(&answer.status) && answer.header("location").is_some_and(|l| l.contains("cloudflareaccess.com"))
}

/// Follow `entry`'s name. Every stage after the first that fails is left unasked.
pub fn follow(cx: &Cx<'_>, docker: &Docker, opened: Result<&Opened, &String>, entry: &Entry) -> Way {
    let host = cx.host;
    let name = entry.name.as_str();
    let mut stages: Vec<Stage> = Vec::new();
    let order: &[&'static str] = if entry.direct {
        &["DNS", "Cloudflare", "tunnel", "Access", "container"]
    } else if entry.public {
        &["DNS", "Cloudflare", "tunnel", "Access", "proxy", "container"]
    } else {
        &["proxy", "container"]
    };
    let health = if entry.health.is_empty() { "/" } else { entry.health.as_str() };
    let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(15));
    let mut run = |stage: &'static str, check: &mut dyn FnMut() -> Result<String, String>| {
        // the container step asks from this server; the health step after it asks as a visitor does,
        // and is asked even when this server's own check could not reach the container
        let blocked = stages.iter().any(|s| s.ok == Some(false) && !(s.name == "container" && stage == "health"));
        if blocked {
            return;
        }
        let (ok, said) = match check() {
            Ok(said) => (true, said),
            Err(said) => (false, said),
        };
        stages.push(Stage { name: stage, ok: Some(ok), said });
    };
    if entry.public {
        run("DNS", &mut || match host.resolve(name, Duration::from_secs(5)) {
            Ok(found) if !found.is_empty() => {
                Ok(format!("{name} is {}", found.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")))
            }
            Ok(_) => Err(format!(
                "no address answers for {name}: its record is missing, or DNS has not caught up yet (`moi cloudflare status`)"
            )),
            Err(e) => Err(format!("{name} cannot be looked up: {e}")),
        });
        // one question as a visitor asks it, read three times
        let mut outside: Option<Result<Response, String>> = None;
        let mut asked = || -> Result<Response, String> {
            let fresh = || client.send("GET", &format!("https://{name}/"), &[], None).map_err(|e| e.to_string());
            outside.get_or_insert_with(fresh).clone()
        };
        run("Cloudflare", &mut || match asked() {
            Ok(answer) if from_cloudflare(&answer) => Ok("Cloudflare answers for the name".to_string()),
            Ok(answer) => Err(format!(
                "what answers at {name} is not Cloudflare (HTTP {}, server {}): the record does not lead to the tunnel",
                answer.status,
                answer.header("server").unwrap_or("unnamed")
            )),
            Err(e) => Err(format!("https://{name}/ does not answer: {e}")),
        });
        run("tunnel", &mut || {
            let answer = asked()?;
            let text = answer.text();
            match answer.status {
                530 | 1033 => {
                    let runs = host
                        .run(&crate::host::Cmd::new("systemctl").args(["is-active", "--quiet", "moi-tunnel.service"]))
                        .is_ok_and(|done| done.success());
                    Err(if runs {
                        "Cloudflare has no connection to the tunnel (error 1033), though moi-tunnel.service runs: `moi cloudflare status` says what is wrong at Cloudflare".to_string()
                    } else {
                        "Cloudflare has no connection to the tunnel (error 1033): moi-tunnel.service does not run. `moi doctor --fix` starts it again, and says why when it cannot".to_string()
                    })
                }
                502..=504
                    if !to_access(&answer)
                        && (text.contains("cloudflared")
                            || text.contains("Bad gateway")
                            || text.contains("error code: 502")) =>
                {
                    Err(if entry.direct {
                        format!(
                            "the tunnel's connector does not reach {} on this server (HTTP {}): does its service run?",
                            entry.app, answer.status
                        )
                    } else {
                        format!(
                            "the tunnel's connector does not reach the proxy (HTTP {}): is the proxy's HTTPS port up?",
                            answer.status
                        )
                    })
                }
                _ => Ok("the tunnel carries the request".to_string()),
            }
        });
        run("Access", &mut || {
            let answer = asked()?;
            match (entry.who, to_access(&answer)) {
                (Who::Me, true) => Ok("Access asks for the sign-in before anything else".to_string()),
                (Who::Me, false) => Err(format!(
                    "{name} answers without a sign-in (HTTP {}): its Access application is missing or not in force (`moi cloudflare status`)",
                    answer.status
                )),
                (Who::Anyone, false) => Ok("no sign-in, as asked: anyone opens it".to_string()),
                (Who::Anyone, true) => {
                    Err("Access asks for a sign-in although anyone should open the name: another application covers it"
                        .to_string())
                }
            }
        });
    }
    if !entry.direct {
        run("proxy", &mut || {
            let opened = opened.map_err(Clone::clone)?;
            match opened.proxy.put(&entry.route()) {
                Ok(applied) if applied.in_force => Ok(format!("{} answers for the name", opened.found.container)),
                Ok(applied) => {
                    Err(applied.why_not.unwrap_or_else(|| "the proxy does not answer for the name".to_string()))
                }
                Err(e) => Err(e.to_string()),
            }
        });
    }
    run("container", &mut || {
        let (at, port, what) = match &entry.to {
            To::Container { name, port } => {
                (super::address_of(docker, name, cx.loaded.config.network.shared.as_deref())?, *port, name.clone())
            }
            To::Host { port } => ("127.0.0.1".to_string(), *port, "this server".to_string()),
            To::Redirect(_) => return Ok("a redirect: nothing behind it".to_string()),
        };
        let local = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
        match local.send_as("GET", &format!("http://{at}:{port}{health}"), Some(name), &[], None) {
            Ok(answer) if answer.status < 500 => {
                Ok(format!("{what} answers on port {port} (HTTP {} at {health})", answer.status))
            }
            Ok(answer) => Err(format!("{what} answers HTTP {} at {health} on port {port}", answer.status)),
            Err(e) => Err(format!("{what} does not answer on port {port}: {e}")),
        }
    });
    // the health path from outside, exactly as the monitor asks it: with the key it sends and the word
    // it looks for, so that the test and the monitor agree on whether it is up
    if entry.public && !entry.health.is_empty() {
        let shared = cx.loaded.config.network.shared.as_deref();
        run("health", &mut || {
            let header = if entry.key {
                match super::Behind::of(docker, &entry.container).key() {
                    Ok(Some(found)) => Some(found),
                    Ok(None) => {
                        return Err(format!(
                            "its monitor is to send {}'s publishable key, and {} publishes none now",
                            entry.app, entry.app
                        ));
                    }
                    Err(why) => {
                        return Err(format!("its monitor is to send {}'s publishable key, and {why}", entry.app));
                    }
                }
            } else {
                None
            };
            let headers: Vec<(String, String)> = header.iter().map(|(h, k)| ((*h).to_string(), k.clone())).collect();
            let sends = if header.is_some() {
                format!(", with {}'s publishable key as its monitor sends it", entry.app)
            } else {
                String::new()
            };
            // only a way moi saw answer here is ever suggested
            let instead = |why: &str| {
                let offer = super::offer(host, docker, shared, entry, why);
                if offer.flag == "--health" || (offer.flag == "--health-key" && !entry.key) {
                    format!(": `moi route edit {name} {} {}` ({})", offer.flag, offer.value, offer.says)
                } else {
                    String::new()
                }
            };
            match client.send("GET", &format!("https://{name}{health}"), &headers, None) {
                Ok(answer) if answer.is_success() => match &entry.keyword {
                    Some(word) if !String::from_utf8_lossy(&answer.body).contains(word.as_str()) => {
                        let why = format!("its answer does not hold \"{word}\"");
                        Err(format!(
                            "https://{name}{health} answers HTTP {}{sends}, but {why}, so its monitor is down{}",
                            answer.status,
                            instead(&why)
                        ))
                    }
                    _ => Ok(format!("https://{name}{health} answers HTTP {} without a sign-in{sends}", answer.status)),
                },
                Ok(answer) if matches!(answer.status, 401 | 403) => {
                    let why = if header.is_some() {
                        format!("{}'s publishable key is refused there", entry.app)
                    } else {
                        crate::apps::asks_key(&entry.app, health)
                            .unwrap_or_else(|| "this path needs the app's key".to_string())
                    };
                    Err(format!(
                        "https://{name}{health} answers HTTP {}{sends}: {why}, so its monitor is down{}",
                        answer.status,
                        instead(&why)
                    ))
                }
                Ok(answer) if to_access(&answer) => Err(format!(
                    "https://{name}{health} asks for the sign-in: the monitor cannot reach it (its bypass application is missing)"
                )),
                Ok(answer) => Err(format!("https://{name}{health} answers HTTP {}{sends}", answer.status)),
                Err(e) => Err(format!("https://{name}{health} does not answer: {e}")),
            }
        });
    }
    // the proxy and the health path from outside reach it: only this server's own check could not
    let outside_ok = stages.iter().any(|s| s.name == "health" && s.ok == Some(true));
    if outside_ok && let Some(container) = stages.iter_mut().find(|s| s.name == "container" && s.ok == Some(false)) {
        container.ok = Some(true);
        container.said = format!("{}: the proxy reaches it; only this server's own check couldn't", container.said);
    }
    let reached: Vec<&'static str> = stages.iter().map(|s| s.name).collect();
    for stage in order.iter().filter(|s| !reached.contains(s)) {
        stages.push(Stage { name: stage, ok: None, said: "not asked".to_string() });
    }
    Way { name: name.to_string(), stages }
}
