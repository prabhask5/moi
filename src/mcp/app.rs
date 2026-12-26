//! Every request to `moi.<domain>`: the connector, OAuth, moi's own pages and what their script asks.
//!
//! Spec: ARCHITECTURE.md § The connector (The front door). [`handle`] takes one request and gives one
//! response: moi-mcp hands it the requests from outside (over the daemon's socket), tests call it
//! directly. Each response carries the same safety headers; a page's form or script call from
//! another origin is refused; a page that is not the approval page, the setup link or the sign-in
//! needs a signed-in session, made with a passkey or the PIN.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use serde_json::{Value, json};

use super::http::{Request, Response};
use super::jobs::Jobs;
use super::pages::{self, Look, Open};
use super::store::{self, Store};
use super::webauthn::Party;
use crate::config::{Loaded, Paths};
use crate::host::Host;
use crate::state::db::Db;

/// The stylesheet, the scripts and the pictures of the prints, built in.
pub const CSS: &str = include_str!("assets/moi.css");
pub static JS: LazyLock<String> = LazyLock::new(|| bare(include_str!("assets/moi.js")));
pub static PRINTS_JS: LazyLock<String> = LazyLock::new(|| bare(include_str!("assets/prints.js")));
pub const PRINTS: &[u8] = include_bytes!("assets/prints.bin");
pub const ICON: &str = include_str!("assets/icon.svg");
/// The icon on a phone's home screen, and on a computer's.
pub const ICON_180: &[u8] = include_bytes!("assets/icon-180.png");
pub const ICON_512: &[u8] = include_bytes!("assets/icon-512.png");
pub const WORKER: &str = include_str!("assets/sw.js");

/// A script as a browser gets it: without its comments, which stand on lines of their own, and its
/// indentation. (No string of the scripts goes over a line.)
fn bare(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut comment = false;
    for line in script.lines().map(str::trim) {
        let starts = line.starts_with("/*");
        if starts || comment {
            comment = !line.ends_with("*/");
        } else if !line.is_empty() && !line.starts_with("//") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// A short hash of the assets, in their addresses, so a new moi's are fetched at once.
pub fn assets_version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let pictures = super::b64::encode(PRINTS);
        store::hash(&format!("{CSS}{}{}{ICON}{WORKER}{pictures}", *JS, *PRINTS_JS))[..10].to_string()
    })
}

/// What a request is handled with.
pub struct Cx {
    pub host: Arc<dyn Host>,
    pub paths: Paths,
    pub jobs: Arc<Jobs>,
    /// Where the pages are served from, when it is not `https://<mcp.hostname>`: a test, or moi run
    /// against a fixture (`http://localhost:8471`).
    pub origin: Option<String>,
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

    /// Whether this request carries a live session of moi's pages.
    pub fn signed_in(&self) -> bool {
        self.req.cookie(COOKIE).is_some_and(|c| self.store().session(c, self.now).unwrap_or(false))
    }

    /// The page's look for this request.
    pub fn look(&self) -> Look {
        let tz =
            self.req.cookie("moi_tz").and_then(|t| t.parse::<i64>().ok()).filter(|t| t.abs() <= 14 * 60).unwrap_or(0);
        let agent = self.req.header("user-agent").unwrap_or_default();
        let verifier = if agent.contains("iPhone") || agent.contains("iPad") {
            "Face ID"
        } else if agent.contains("Macintosh") {
            "Touch ID"
        } else {
            "your passkey"
        };
        let mut look = Look {
            now: self.now,
            tz,
            verifier,
            assets: assets_version(),
            waiting: 0,
            grants: 0,
            keys: 0,
            open: Vec::new(),
        };
        if self.signed_in() {
            let s = self.store();
            look.waiting = s.waiting(self.now).map_or(0, |w| w.len());
            look.grants = s.grants(self.now).map_or(0, |g| g.len());
            look.keys = s.passkeys().map_or(0, |k| k.len());
            let open = s.windows(self.now).unwrap_or_default().into_iter();
            look.open = open.map(|w| Open { root: w.kind == "root", grant: w.grant, until: w.until }).collect();
        }
        look
    }
}

/// The session cookie of moi's pages.
pub const COOKIE: &str = "__Host-moi";
/// How long a signed-in session lasts.
pub const SESSION: i64 = 12 * 3600;

fn csp() -> &'static str {
    "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"
}

/// The safety headers every response carries.
fn harden(mut r: Response, path: &str) -> Response {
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
        r.headers.push(("content-security-policy".into(), csp().into()));
    }
    if r.get("cache-control").is_none() {
        let cache = if path.starts_with("/assets/") { "public, max-age=31536000, immutable" } else { "no-store" };
        r.headers.push(("cache-control".into(), cache.into()));
    }
    r
}

/// A JSON error the script shows in words.
pub fn refuse(status: u16, words: &str) -> Response {
    Response::json(status, &json!({ "ok": false, "error": words }))
}

/// The hostname moi's pages and the connector answer on.
pub fn hostname(loaded: &Loaded) -> Option<String> {
    loaded.config.mcp.hostname.clone().or_else(|| loaded.config.cloudflare.domain.as_ref().map(|d| format!("moi.{d}")))
}

/// Handle one request.
pub fn handle(cx: &Cx, req: &Request) -> Response {
    let path = req.path.clone();
    let response = route(cx, req);
    harden(response, &path)
}

fn static_file(path: &str) -> Option<Response> {
    Some(match path {
        "/assets/moi.css" => Response::with(200, "text/css; charset=utf-8", CSS),
        "/assets/moi.js" => Response::with(200, "text/javascript; charset=utf-8", JS.as_str()),
        "/assets/prints.js" => Response::with(200, "text/javascript; charset=utf-8", PRINTS_JS.as_str()),
        "/assets/prints.bin" => Response::with(200, "application/octet-stream", PRINTS.to_vec()),
        "/assets/icon.svg" => Response::with(200, "image/svg+xml", ICON),
        "/assets/icon-180.png" => Response::with(200, "image/png", ICON_180.to_vec()),
        "/assets/icon-512.png" => Response::with(200, "image/png", ICON_512.to_vec()),
        // the service worker is fetched again on every visit, at the root of the site
        "/sw.js" => {
            Response::with(200, "text/javascript; charset=utf-8", WORKER.replace("__VERSION__", assets_version()))
                .header("cache-control", "no-cache")
                .header("service-worker-allowed", "/")
        }
        "/manifest.webmanifest" => Response::json(
            200,
            &json!({
                "name": "moi", "short_name": "moi", "start_url": "/", "scope": "/", "display": "standalone",
                "background_color": "#F5F0E6", "theme_color": "#F5F0E6",
                "icons": [
                    { "src": "/assets/icon.svg", "sizes": "any", "type": "image/svg+xml" },
                    { "src": "/assets/icon-180.png", "sizes": "180x180", "type": "image/png" },
                    { "src": "/assets/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable" }
                ]
            }),
        )
        .header("content-type", "application/manifest+json"),
        _ => return None,
    })
}

/// The answer to a request served in place of moi's own pages: what moi-mcp answers on its own.
pub fn served_alone(req: &Request) -> Option<Response> {
    if req.method != "GET" && req.method != "HEAD" {
        return None;
    }
    static_file(&req.path).map(|r| harden(r, &req.path))
}

/// What runs without a request, every 30 seconds in the daemon: approvals that ran out, windows
/// that ended and their pushes ([`super::approvals::tidy`]).
pub fn tick(cx: &Cx) {
    let req = Request { method: "GET".into(), path: "/".into(), ..Request::default() };
    let _ = within(cx, &req, |here| {
        super::approvals::tidy(here);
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
fn within(cx: &Cx, req: &Request, then: impl FnOnce(&Here<'_>) -> Response) -> Response {
    let loaded = match crate::config::load(cx.host.as_ref(), &cx.paths) {
        Ok(l) => l,
        Err(e) => return refuse(503, &format!("moi's configuration does not load: {e}")),
    };
    if req.path == "/health" {
        return Response::json(200, &json!({ "ok": loaded.config.mcp.enabled }));
    }
    if (req.path == "/demo" || req.path.starts_with("/demo/")) && loaded.config.app.demo {
        return crate::web::demo(req);
    }
    if !loaded.config.mcp.enabled {
        return refuse(404, "moi's connector is off: `moi init mcp` turns it on");
    }
    let Some(name) = hostname(&loaded) else {
        return refuse(503, "moi's connector has no name: set [mcp] hostname, or [cloudflare] domain");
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

fn answer(here: &Here<'_>) -> Response {
    let req = here.req;
    let method = req.method.as_str();
    let segments: Vec<&str> = req.path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    // a page's form or script call must come from moi's own page
    let page_post = method == "POST" && !matches!(segments.first().copied(), Some("mcp" | "oauth" | ".well-known"))
        || (method == "POST" && segments.as_slice() == ["oauth", "authorize"]);
    if page_post && !same_origin(req, &here.party.origin) {
        return refuse(403, "a form from another site: moi takes its own forms only");
    }
    match (method, segments.as_slice()) {
        (_, [".well-known", ..]) | (_, ["oauth", ..]) => super::oauth::handle(here, &segments),
        (_, ["mcp"]) => super::tools::handle(here),
        ("GET", []) => page(here, pages_home),
        ("GET", ["approve", id]) => super::approvals::page(here, id),
        ("POST", ["approve", id, "deny"]) => super::approvals::deny_form(here, id),
        ("GET", ["grants"]) => page(here, super::approvals::grants_page),
        ("POST", ["grants", id, "end"]) => signed(here, |h| super::approvals::end_grant(h, id)),
        ("GET", ["grants", id, kind @ ("root" | "writes")]) => {
            page(here, |h| super::approvals::window_page(h, id, kind))
        }
        ("POST", ["windows", id, "end"]) => signed(here, |h| super::approvals::end_window(h, id)),
        ("GET", ["activity"]) => page(here, |h| {
            let calls = h.store().calls(300).unwrap_or_default();
            let filter = h.req.query.get("f").map_or("all", String::as_str);
            Response::html(pages::activity(&h.look(), &calls, filter))
        }),
        ("GET", ["passkeys"]) => {
            page(here, |h| Response::html(pages::passkeys(&h.look(), &h.store().passkeys().unwrap_or_default())))
        }
        ("GET", ["setup", code]) => super::auth::setup_page(here, code),
        ("GET", ["signin"]) => {
            Response::html(pages::sign_in(&here.look(), here.req.query.get("then").map_or("/", String::as_str)))
        }
        ("GET", ["pin"]) => super::auth::pin_page(here),
        ("POST", ["pin"]) => super::auth::pin(here),
        ("GET", ["api", "webauthn"]) => super::auth::begin(here),
        ("POST", ["api", "webauthn"]) => super::auth::finish(here),
        _ => Response::with(
            404,
            "text/html; charset=utf-8",
            pages::trouble(&here.look(), "Not here", "moi has no page at this address."),
        ),
    }
}

fn same_origin(req: &Request, origin: &str) -> bool {
    match (req.header("origin"), req.header("sec-fetch-site")) {
        (Some(o), _) => o == origin,
        (None, Some(site)) => site == "same-origin",
        (None, None) => false,
    }
}

/// A page that needs a signed-in session: the sign-in page in its place otherwise.
fn page(here: &Here<'_>, render: impl FnOnce(&Here<'_>) -> Response) -> Response {
    if !here.signed_in() {
        let then = if here.req.path.starts_with('/') { here.req.path.clone() } else { "/".into() };
        return Response::with(401, "text/html; charset=utf-8", pages::sign_in(&here.look(), &then));
    }
    render(here)
}

/// A form that needs a signed-in session.
fn signed(here: &Here<'_>, act: impl FnOnce(&Here<'_>) -> Response) -> Response {
    if !here.signed_in() {
        return refuse(401, "sign in first: your session ended");
    }
    act(here)
}

fn pages_home(here: &Here<'_>) -> Response {
    let home = super::approvals::home(here);
    Response::html(pages::home(&here.look(), &home))
}

/// A cookie that signs the browser in to moi's pages.
pub fn session_cookie(here: &Here<'_>) -> Option<String> {
    let cookie = store::random(here.host(), 32).ok()?;
    here.store().add_session(&cookie, here.now, here.now + SESSION).ok()?;
    Some(format!("{COOKIE}={cookie}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={SESSION}"))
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
