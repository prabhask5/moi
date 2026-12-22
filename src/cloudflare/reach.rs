//! Whether a port of this server is reached from outside the home: a small Worker in the user's own
//! Cloudflare account opens a TCP connection to the server's public address and says what answered
//! (ARCHITECTURE.md § The house (The router port)). A test from inside the home proves nothing: most
//! routers pass a connection to their own public address back in (hairpin), whatever they forward.
//!
//! The Worker answers only a request that carries the key moi gave it, and connects only where it is
//! told; it is moi's, named `moi-<server>-reach`, kept in `moi.db` and removed by `moi uninstall`.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Api, ApiError, text};
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place};

const SETTING: &str = "cloudflare.reach";

/// The Worker: one TCP connection to `host:port`, the first line that answers, or why none did.
pub const SCRIPT: &str = r#"import { connect } from "cloudflare:sockets";

export default {
  async fetch(request, env) {
    if (request.headers.get("x-moi-key") !== env.KEY) {
      return Response.json({ error: "not moi" }, { status: 403 });
    }
    const url = new URL(request.url);
    const host = url.searchParams.get("host") || request.headers.get("cf-connecting-ip");
    const port = Number(url.searchParams.get("port") || "22");
    const answer = { address: host, port, reached: false };
    try {
      const socket = connect({ hostname: host, port });
      const reader = socket.readable.getReader();
      const first = await Promise.race([
        reader.read(),
        new Promise((_, no) => setTimeout(() => no(new Error("nothing answered within 8 seconds")), 8000)),
      ]);
      answer.reached = true;
      answer.banner = first.value ? new TextDecoder().decode(first.value).split("\n")[0].trim().slice(0, 80) : "";
      await socket.close();
    } catch (e) {
      answer.error = String((e && e.message) || e);
    }
    return Response.json(answer);
  },
};
"#;

/// The Worker moi made: its name, where it answers, and the key it wants.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worker {
    pub account: String,
    pub script: String,
    pub url: String,
    pub key: String,
}

/// The Worker moi made, as written down.
pub fn kept(db: &Db) -> Option<Worker> {
    db.setting(SETTING).and_then(|text| serde_json::from_str(&text).ok())
}

/// What the Worker found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// Something answered from outside: the first line it said (`SSH-2.0-…`).
    Reached(String),
    /// Nothing answered from outside: why, in the Worker's words.
    Unreached(String),
    /// No look from outside could be had: why (no token, a permission it lacks, the Worker not up).
    Cannot(String),
}

/// The Worker's name for a server: `moi-atlas-reach`.
pub fn script_name(server: &str) -> String {
    format!("moi-{}-reach", crate::routes::label(server))
}

/// Make the Worker where it is not, or find it written down; `Err` says why there is none.
pub fn ensure(host: &Arc<dyn Host>, api: &Api, db: &Db, server: &str) -> Result<Worker, String> {
    let script = script_name(server);
    if let Some(worker) = kept(db).filter(|w| w.script == script) {
        return Ok(worker);
    }
    let why = |e: ApiError| match e {
        ApiError::Forbidden => format!(
            "the Cloudflare token lacks {} (for devbox): add it to the token, then `moi devbox up`",
            super::token::WORKERS.name
        ),
        other => format!("Cloudflare: {other}"),
    };
    let accounts = api.call("GET", "/accounts", None).map_err(why)?;
    let account = text(&accounts[0]["id"]).to_string();
    if account.is_empty() {
        return Err("the Cloudflare token sees no account".to_string());
    }
    let subdomain = api.call("GET", &format!("/accounts/{account}/workers/subdomain"), None).map_err(why)?;
    let subdomain = text(&subdomain["subdomain"]).to_string();
    if subdomain.is_empty() {
        return Err("the Cloudflare account has no workers.dev address yet: open Workers & Pages once at https://dash.cloudflare.com (it asks for one), then `moi devbox up`".to_string());
    }
    let key = host
        .random_bytes(24)
        .map(|bytes| crate::context::share::hex(&bytes))
        .map_err(|e| format!("no random key: {e}"))?;
    let metadata = json!({
        "main_module": "reach.js",
        "compatibility_date": "2025-01-01",
        "bindings": [{ "type": "secret_text", "name": "KEY", "text": key }],
    });
    api.put_module(&format!("/accounts/{account}/workers/scripts/{script}"), &metadata, "reach.js", SCRIPT)
        .map_err(why)?;
    api.call(
        "POST",
        &format!("/accounts/{account}/workers/scripts/{script}/subdomain"),
        Some(&json!({ "enabled": true, "previews_enabled": false })),
    )
    .map_err(why)?;
    let worker = Worker { account, url: format!("https://{script}.{subdomain}.workers.dev/"), script, key };
    db.set_setting(SETTING, &serde_json::to_string(&worker).unwrap_or_default());
    crate::talk::changed(
        host.as_ref(),
        Change::new(
            Place::Cloudflare,
            format!("the Worker {}", worker.script),
            "it tries devbox's SSH port from outside your home: a try from inside proves nothing",
        )
        .before("none: moi knew of no Worker of its own")
        .after(format!("answers at {} (only with moi's key)", worker.url))
        .undo("`moi uninstall` removes it, or Workers & Pages at Cloudflare"),
    );
    Ok(worker)
}

/// Have the Worker connect to `address:port`, from outside.
pub fn connect_from_outside(host: &Arc<dyn Host>, worker: &Worker, address: &str, port: u16) -> Reach {
    // without an address the Worker connects back to the one asking: this server's, seen from outside
    let url = if address.is_empty() {
        format!("{}?port={port}", worker.url)
    } else {
        format!("{}?host={}&port={port}", worker.url, crate::net::encode(address))
    };
    let answer = crate::net::Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(20)).send(
        "GET",
        &url,
        &[("x-moi-key".to_string(), worker.key.clone())],
        None,
    );
    let answer = match answer {
        Ok(answer) if (200..300).contains(&answer.status) => answer,
        Ok(answer) => {
            return Reach::Cannot(format!(
                "moi's Worker at Cloudflare answered {} (it can take a minute to start)",
                answer.status
            ));
        }
        Err(e) => return Reach::Cannot(format!("moi's Worker at Cloudflare did not answer: {e}")),
    };
    let said: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
    if said["reached"] == true {
        Reach::Reached(text(&said["banner"]).to_string())
    } else {
        let why = text(&said["error"]);
        Reach::Unreached(if why.is_empty() { "nothing answered".to_string() } else { why.to_string() })
    }
}

/// Try `address:port` from outside, making the Worker first where there is none. Without a token,
/// or with one that may not make Workers, the answer is [`Reach::Cannot`] with why.
pub fn try_from_outside(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    paths: &crate::config::Paths,
    db: &Db,
    address: &str,
    port: u16,
) -> Reach {
    let Some(token) = super::token::of(host.as_ref(), config, paths) else {
        return Reach::Cannot(
            "moi tries the port from outside through a small Worker at Cloudflare, and has no Cloudflare token: `moi devbox up` asks for one".to_string(),
        );
    };
    let api = Api::new(host, token);
    match ensure(host, &api, db, &config.server.name) {
        Ok(worker) => connect_from_outside(host, &worker, address, port),
        Err(why) => Reach::Cannot(why),
    }
}

/// `moi uninstall`: the Worker goes.
pub fn remove(api: &Api, db: &Db) -> Result<Option<String>, ApiError> {
    let Some(worker) = kept(db) else { return Ok(None) };
    match api.call("DELETE", &format!("/accounts/{}/workers/scripts/{}", worker.account, worker.script), None) {
        Ok(_) | Err(ApiError::NotFound) => {}
        Err(e) => return Err(e),
    }
    db.unset_setting(SETTING);
    crate::talk::changed(
        api.host(),
        Change::new(Place::Cloudflare, format!("the Worker {}", worker.script), "moi is removed")
            .before(format!("answered at {}", worker.url))
            .after("gone")
            .undo("none needed: moi makes it again when it needs to see this server from outside"),
    );
    Ok(Some(worker.script))
}
