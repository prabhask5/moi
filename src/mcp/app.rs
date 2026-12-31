//! Every request to moi's public name ([app] `hostname`): the app's files, what its pages ask, the connector and OAuth.
//!
//! Spec: ARCHITECTURE.md § The app (The front door) and § The connector. [`handle`] takes one request
//! and gives one response: moi-app hands it the requests from outside (over the daemon's socket), tests
//! call it directly. Each response carries the same safety headers. The files hold nothing of the
//! server, so anyone who reaches the address gets them; everything of the server is asked through
//! [`crate::app::api`], which knows who asks.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use super::http::{Request, Response};
use super::jobs::Jobs;
use super::store::{self, Store};
use super::webauthn::Party;
use crate::app::live::Live;
use crate::config::{Loaded, Pages, Paths};
use crate::host::Host;
use crate::state::db::Db;

/// What a request is handled with.
#[derive(Clone)]
pub struct Cx {
    pub host: Arc<dyn Host>,
    pub paths: Paths,
    pub jobs: Arc<Jobs>,
    /// Where the pages are served from, when it is not `https://<app.hostname>`: a test, or moi run
    /// against a fixture (`http://localhost:8471`).
    pub origin: Option<String>,
    /// What the pages are drawn from, kept between requests.
    pub live: Arc<Live>,
}

impl Cx {
    #[must_use]
    pub fn new(host: Arc<dyn Host>, paths: Paths, db: std::path::PathBuf, origin: Option<String>) -> Self {
        Self { jobs: Jobs::new(Arc::clone(&host), db), host, paths, origin, live: Live::new() }
    }
}

impl std::fmt::Debug for Cx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cx").field("origin", &self.origin).finish_non_exhaustive()
    }
}

/// One request's world: the configuration, the database, where it is served from, now.
#[allow(missing_debug_implementations)] // the database and the configuration, which say nothing worth printing
pub struct Here<'a> {
    pub cx: &'a Cx,
    pub loaded: Loaded,
    pub db: Db,
    pub party: Party,
    pub now: i64,
    pub req: &'a Request,
}

impl Here<'_> {
    pub fn store(&self) -> Store<'_> {
        Store::new(&self.db)
    }

    pub fn host(&self) -> &dyn Host {
        self.cx.host.as_ref()
    }

    /// The passkeys may be others now: moi-terminal, which checks them itself, is told.
    pub fn keys_changed(&self) {
        crate::app::terminal::keep_keys(self.host(), &self.loaded, &self.db, self.cx.origin.as_deref());
    }
}

/// The session cookie of moi's pages.
pub const COOKIE: &str = "__Host-moi";

/// The safety headers every response carries.
fn harden(mut r: Response) -> Response {
    let headers = [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("permissions-policy", "camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
        ("strict-transport-security", "max-age=31536000"),
    ];
    for (n, v) in headers {
        if r.get(n).is_none() {
            r.headers.push((n.into(), v.into()));
        }
    }
    if r.get("content-security-policy").is_none() {
        r.headers.push(("content-security-policy".into(), crate::web::policy().into()));
    }
    if r.get("cache-control").is_none() {
        r.headers.push(("cache-control".into(), "no-store".into()));
    }
    r
}

/// A refusal in the one shape every error of moi's app has; the word to act on goes by its status.
pub fn refuse(status: u16, words: &str) -> Response {
    let code = match status {
        400 => "not_understood",
        401 => "signed_out",
        403 => "not_allowed",
        404 => "not_found",
        405 => "no_such_method",
        409 => "not_done",
        410 => "gone",
        429 => "wait",
        503 => "not_ready",
        _ => "failed",
    };
    Response::refused(status, code, words)
}

/// The hostname moi's pages and the connector answer on.
pub fn hostname(loaded: &Loaded) -> Option<String> {
    name_of(&loaded.config)
}

/// The same, of a configuration alone.
pub fn name_of(config: &crate::config::Config) -> Option<String> {
    config.app.hostname.clone().or_else(|| config.cloudflare.domain.as_ref().map(|d| format!("moi.{d}")))
}

/// Handle one request.
pub fn handle(cx: &Cx, req: &Request) -> Response {
    harden(route(cx, req))
}

/// The answer to a request for one of the app's own files: what moi-app answers on its own.
pub fn served_alone(req: &Request) -> Option<Response> {
    if req.method != "GET" && req.method != "HEAD" {
        return None;
    }
    crate::web::served(req, "").map(harden)
}

/// An answer moi-app gives in the daemon's place, with the headers every answer carries.
pub fn handed(r: Response) -> Response {
    harden(r)
}

/// What runs without a request, every 30 seconds in the daemon: approvals that ran out, windows
/// that ended and their pushes ([`super::approvals::tidy`]).
pub fn tick(cx: &Cx) {
    let req = Request { method: "GET".into(), path: "/".into(), ..Request::default() };
    let _ = within(cx, &req, |here| {
        super::approvals::tidy(here);
        crate::context::link::expire(&here.db, here.now);
        here.keys_changed();
        Response::default()
    });
}

fn route(cx: &Cx, req: &Request) -> Response {
    if let Some(r) = served_alone(req) {
        return r;
    }
    within(cx, req, |here| {
        super::approvals::tidy(here);
        answer(here)
    })
}

/// Run `then` with what a request is answered with: the configuration, moi.db, the origin.
pub fn within(cx: &Cx, req: &Request, then: impl FnOnce(&Here<'_>) -> Response) -> Response {
    let loaded = match crate::config::load(cx.host.as_ref(), &cx.paths) {
        Ok(l) => l,
        Err(e) => return refuse(503, &format!("moi's configuration does not load: {e}")),
    };
    if req.path == "/health" {
        return Response::json(200, &json!({ "ok": loaded.config.app.enabled }));
    }
    if (req.path == "/demo" || req.path.starts_with("/demo/")) && loaded.config.app.enabled && loaded.config.app.demo {
        return crate::web::demo(req);
    }
    if !loaded.config.app.enabled {
        return refuse(404, "moi's app is off: `moi init app` turns it on");
    }
    let Some(name) = hostname(&loaded) else {
        return refuse(503, "moi's app has no name: set [app] hostname, or [cloudflare] domain");
    };
    let origin = cx.origin.clone().unwrap_or_else(|| format!("https://{name}"));
    let id = origin.split("://").nth(1).unwrap_or(&name).split(':').next().unwrap_or(&name).to_string();
    let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    if state.ensure(cx.host.as_ref()).is_err() {
        return refuse(503, "moi's state cannot be written");
    }
    let db = match state.open_db(cx.host.as_ref()) {
        Ok(db) => db,
        Err(e) => return refuse(503, &format!("moi.db does not open: {e}")),
    };
    let now = store::now(cx.host.as_ref());
    let here = Here { cx, loaded, db, party: Party { id, origin }, now, req };
    then(&here)
}

/// The app's own addresses, by their first part, and which of them an app with only the connector's
/// pages has.
const PAGES: &[(&str, bool)] = &[
    ("", true),
    ("apps", false),
    ("terminal", false),
    ("mcp-sessions", true),
    ("server", false),
    ("settings", true),
    ("approve", true),
    ("setup", true),
    ("signin", true),
];

fn answer(here: &Here<'_>) -> Response {
    let req = here.req;
    let method = req.method.as_str();
    let segments: Vec<&str> = req.path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let first = segments.first().copied().unwrap_or_default();
    // what a browser of the user's asks comes from moi's own page; what comes with a token is no browser's
    let ours = first == "api" && req.header("authorization").is_none();
    if method == "POST"
        && (ours || segments.as_slice() == ["oauth", "authorize"])
        && !same_origin(req, &here.party.origin)
    {
        let browser = ["origin", "sec-fetch-site", "cookie"].iter().any(|h| req.header(h).is_some());
        if ours && !browser {
            return refuse(401, "this needs an API token: send it with `Authorization: Bearer`");
        }
        return refuse(403, "a request from another site: moi takes its own pages' only");
    }
    let connector = here.loaded.config.mcp.enabled;
    match (method, segments.as_slice()) {
        (_, ["api", "v1", rest @ ..]) => crate::app::api::handle(here, rest),
        // a page that has been open since before the API had this address: a redirect makes it load itself anew
        ("GET", ["api", ..]) if req.header("sec-fetch-site") == Some("same-origin") => Response::redirect("/"),
        (_, ["api", ..]) => refuse(404, "moi's API is under /api/v1: /api/v1/openapi.json describes it"),
        (_, [".well-known" | "oauth" | "mcp", ..]) if !connector => {
            refuse(404, "moi's connector is off: `moi init mcp` turns it on")
        }
        ("GET" | "HEAD", ["setup", code]) => crate::web::setup(code, 200),
        ("GET" | "HEAD", ["oauth", "authorize"]) => crate::web::page("", 200),
        (_, [".well-known", ..] | ["oauth", ..]) => super::oauth::handle(here, &segments),
        (_, ["mcp"]) => {
            let answer = super::tools::handle(here);
            // what a session asked for or did is on the pages: they hear of it at once
            here.cx.live.stir();
            answer
        }
        // the context link: for whoever has its address
        ("GET" | "HEAD", ["context", word @ ..]) => {
            crate::context::link::answer(&here.db, here.now, &word.join("/"), method == "HEAD")
        }
        ("GET" | "HEAD", _) => {
            let all = here.loaded.config.app.pages == Pages::All;
            let known = PAGES.iter().any(|(name, connectors)| *name == first && (all || *connectors));
            crate::web::page("", if known { 200 } else { 404 })
        }
        _ => refuse(405, "moi takes no such request here"),
    }
}

fn same_origin(req: &Request, origin: &str) -> bool {
    match (req.header("origin"), req.header("sec-fetch-site")) {
        (Some(o), _) => o == origin,
        (None, Some(site)) => site == "same-origin",
        (None, None) => false,
    }
}

/// The fields of a request's JSON or form body as text.
pub fn fields(req: &Request) -> BTreeMap<String, String> {
    match req.json() {
        Value::Object(map) => {
            map.into_iter().map(|(k, v)| (k, v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect()
        }
        _ => req.form(),
    }
}
