//! moi's app as files: its pages, scripts, stylesheets and pictures, built into the binary, and the
//! demo, which is the same app on an invented server in the browser.
//!
//! Spec: ARCHITECTURE.md § The app. The app's files carry a hash of all of them in their address, so a
//! browser keeps them for a year and a new moi's are fetched at once. Everything the demo loads is under
//! `/demo`, so that one path can be left open where the rest stands behind a sign-in: it holds nothing of
//! the server, and nothing here reads a request beyond its address and one cookie.

use std::borrow::Cow;
use std::io::Write as _;
use std::sync::LazyLock;

use serde_json::json;

use crate::mcp::http::{Request, Response};
use crate::mcp::store;

struct File {
    name: &'static str,
    kind: &'static str,
    bytes: Cow<'static, [u8]>,
    /// The same, gzipped, where that makes it smaller.
    packed: Option<Vec<u8>>,
}

const SCRIPT: &str = "text/javascript; charset=utf-8";
const STYLE: &str = "text/css; charset=utf-8";
const SHELL: &str = include_str!("web/shell.html");
const SWITCH: &str = include_str!("web/switch.html");
const WORKER: &str = include_str!("web/sw.js");

/// The files the app opens with: what the service worker keeps. The rest is fetched when it is needed.
const OPENS_WITH: &[&str] = &[
    "app.js",
    "asking.js",
    "dots.js",
    "graph.js",
    "moves.js",
    "opening.js",
    "pages.js",
    "parts.js",
    "patch.js",
    "server.js",
    "stamp.js",
    "words.js",
    "style.css",
    "pictures.bin",
    "television.json",
    "television-day.webp",
    "television-night.webp",
];

/// A script or a stylesheet as a browser gets it: without its comments, which stand on lines of their own,
/// and its indentation. (No string in them goes over a line.)
pub fn bare(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut comment = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("/*") || comment {
            comment = !line.ends_with("*/");
        } else if !line.is_empty() && !line.starts_with("//") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn packed(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(bytes).ok()?;
    gz.finish().ok().filter(|z| z.len() * 10 < bytes.len() * 9)
}

macro_rules! ours {
    ($kind:expr, $($name:literal),+) => {
        vec![$((concat!($name), $kind, Cow::Owned(bare(include_str!(concat!("web/", $name))).into_bytes()))),+]
    };
}
macro_rules! as_is {
    ($kind:expr, $($name:literal),+) => {
        vec![$((concat!($name), $kind, Cow::Borrowed(include_bytes!(concat!("web/", $name)).as_slice()))),+]
    };
}

static FILES: LazyLock<Vec<File>> = LazyLock::new(|| {
    let mut all: Vec<(&'static str, &'static str, Cow<'static, [u8]>)> = ours!(
        SCRIPT,
        "app.js",
        "asking.js",
        "demo.js",
        "dots.js",
        "graph.js",
        "moves.js",
        "opening.js",
        "pages.js",
        "parts.js",
        "patch.js",
        "scenes.js",
        "server.js",
        "shell.js",
        "stamp.js",
        "terminal.js",
        "words.js",
        "world.js"
    );
    all.extend(ours!(STYLE, "style.css", "demo.css"));
    all.extend(as_is!(SCRIPT, "xterm/xterm.mjs", "xterm/fit.mjs", "xterm/links.mjs"));
    all.extend(as_is!(STYLE, "xterm/xterm.css"));
    all.extend(as_is!("application/json", "television.json"));
    all.extend(as_is!("application/octet-stream", "pictures.bin"));
    all.extend(as_is!("image/webp", "television-day.webp", "television-night.webp"));
    all.extend(as_is!("image/png", "icon-180.png", "icon-512.png", "tab-day.png", "tab-night.png"));
    all.into_iter()
        .map(|(name, kind, bytes)| {
            let text = kind.starts_with("text/") || kind.ends_with("json");
            File { name, kind, packed: text.then(|| packed(&bytes)).flatten(), bytes }
        })
        .collect()
});

/// A short hash of all of the app's files, in their address.
pub fn version() -> &'static str {
    static V: LazyLock<String> = LazyLock::new(|| {
        let mut all = format!("{SHELL}{SWITCH}{WORKER}");
        for f in FILES.iter() {
            all.push_str(f.name);
            all.push_str(&crate::mcp::b64::encode(&f.bytes));
        }
        store::hash(&all)[..12].to_string()
    });
    &V
}

/// How many bytes of the app's files cross the network, by name: what the budgets hold.
pub fn sizes() -> Vec<(&'static str, usize)> {
    FILES.iter().map(|f| (f.name, f.packed.as_ref().map_or(f.bytes.len(), Vec::len))).collect()
}

/// The page every address of the app answers with; the app itself reads the address.
pub fn page(base: &str, status: u16) -> Response {
    Response::with(status, "text/html; charset=utf-8", SHELL.replace("{base}", base).replace("{version}", version()))
}

/// What the app's pages may load: their own files, and nothing written into the page. A style of one
/// element (`style="…"`) is allowed: the app sets sizes that way, and every value of it is its own.
pub fn policy() -> &'static str {
    "default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"
}

fn file(req: &Request, rest: &str) -> Option<Response> {
    let (v, name) = rest.split_once('/')?;
    let f = FILES.iter().find(|f| f.name == name)?;
    let gzip = req.header("accept-encoding").is_some_and(|a| a.split(',').any(|e| e.trim().starts_with("gzip")));
    let mut r = match &f.packed {
        Some(z) if gzip => Response::with(200, f.kind, z.clone()).header("content-encoding", "gzip"),
        _ => Response::with(200, f.kind, f.bytes.to_vec()),
    };
    if f.packed.is_some() {
        r = r.header("vary", "accept-encoding");
    }
    // an address of another moi's files answers with this one's, but is not kept
    let keep = if v == version() { "public, max-age=31536000, immutable" } else { "no-store" };
    Some(r.header("cache-control", keep))
}

/// The page a new device starts with. An iPhone keeps moi on its Home Screen by its manifest, and opens
/// what that says: on this page, this page, so that the setup goes on there.
pub fn setup(code: &str, status: u16) -> Response {
    let mut r = page("", status);
    if is_code(code) {
        let text = String::from_utf8_lossy(&r.body)
            .replace("/manifest.webmanifest", &format!("/manifest.webmanifest?setup={code}"));
        r.body = text.into_bytes();
    }
    r
}

fn is_code(code: &str) -> bool {
    (8..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn manifest(base: &str, setup: Option<&str>) -> Response {
    let start = setup.filter(|c| is_code(c)).map_or_else(|| "/".to_string(), |c| format!("/setup/{c}"));
    let at = |name: &str| format!("{base}/app/{}/{name}", version());
    Response::json(
        200,
        &json!({
            "id": format!("{base}/"), "name": if base.is_empty() { "moi" } else { "moi demo" }, "short_name": "moi",
            "start_url": format!("{base}{start}"), "scope": format!("{base}/"), "display": "standalone",
            "background_color": "#F5F0E6", "theme_color": "#F5F0E6",
            "icons": [
                { "src": at("icon-180.png"), "sizes": "180x180", "type": "image/png" },
                { "src": at("icon-512.png"), "sizes": "512x512", "type": "image/png", "purpose": "any maskable" }
            ]
        }),
    )
    .header("content-type", "application/manifest+json")
    .header("cache-control", "no-cache")
}

fn worker(base: &str) -> Response {
    let files: Vec<String> = OPENS_WITH.iter().map(|f| format!("{base}/app/{}/{f}", version())).collect();
    let text = WORKER
        .replace("{base}", base)
        .replace("{scope}", if base.is_empty() { "" } else { "-demo" })
        .replace("{version}", version())
        .replace("{files}", &json!(files).to_string());
    Response::with(200, SCRIPT, bare(&text))
        .header("cache-control", "no-cache")
        .header("service-worker-allowed", format!("{base}/"))
}

/// The files of the app under `base`: "" or "/demo". None where the address is not one of a file.
pub fn served(req: &Request, base: &str) -> Option<Response> {
    let rest = req.path.strip_prefix(base)?;
    match rest {
        "/manifest.webmanifest" => Some(manifest(base, req.query.get("setup").map(String::as_str))),
        "/sw.js" => Some(worker(base)),
        _ => file(req, rest.strip_prefix("/app/")?),
    }
}

// ------------------------------------------------------------------ the demo

/// The cookie that says this browser is shown the demo.
pub const DEMO: &str = "moi-demo";

/// Whether this browser is shown the demo.
pub fn demo_is_on(req: &Request) -> bool {
    req.cookie(DEMO) == Some("on")
}

fn cookie(on: bool) -> String {
    let age = if on { 180 * 86400 } else { 0 };
    format!("{DEMO}={}; Path=/; Max-Age={age}; SameSite=Lax; HttpOnly", if on { "on" } else { "off" })
}

/// The answer to an address under `/demo`: the switch, the app on its invented server, or its files.
/// Nothing of the server is in any of them.
pub fn demo(req: &Request) -> Response {
    let rest = req.path.strip_prefix("/demo").unwrap_or_default();
    match (req.method.as_str(), rest) {
        ("POST", "/start") => Response::redirect("/demo/").header("set-cookie", cookie(true)),
        ("GET" | "HEAD", "/end") => Response::redirect("/demo/start").header("set-cookie", cookie(false)),
        ("GET" | "HEAD", "/start") => Response::html(SWITCH.replace("{version}", version())),
        ("GET" | "HEAD", _) => served(req, "/demo").unwrap_or_else(|| match demo_is_on(req) {
            true => page("/demo", 200),
            false => Response::redirect("/demo/start"),
        }),
        _ => Response::new(405),
    }
    .header("content-security-policy", policy())
}
