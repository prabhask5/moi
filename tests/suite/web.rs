//! moi's app as files, and the demo's addresses (ARCHITECTURE.md § The app): what is served, to whom,
//! with which headers, and how much of it crosses the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use cestmoi::mcp::http::{Request, Response};
use cestmoi::web;

fn ask(method: &str, path: &str, headers: &[(&str, &str)]) -> Response {
    let headers = headers.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect();
    web::demo(&Request { method: method.into(), path: path.into(), headers, ..Request::default() })
}
const ON: (&str, &str) = ("cookie", "moi-demo=on");

fn body(r: &Response) -> String {
    String::from_utf8(r.body.clone()).unwrap()
}

#[test]
fn the_demo_leads_to_its_switch_until_it_is_on() {
    for path in ["/demo", "/demo/", "/demo/apps/photos", "/demo/approve/photos", "/demo/anything/else"] {
        let r = ask("GET", path, &[]);
        assert_eq!((r.status, r.get("location")), (303, Some("/demo/start")), "{path}");
        let r = ask("GET", path, &[ON]);
        assert_eq!(r.status, 200, "{path}");
        assert!(body(&r).contains("/demo/app/"), "{path}");
    }
    let r = ask("GET", "/demo/start", &[]);
    assert!(r.status == 200 && body(&r).contains("Open the demo"));
}

#[test]
fn the_switch_sets_a_cookie_that_says_nothing_but_on() {
    let on = ask("POST", "/demo/start", &[]);
    assert_eq!((on.status, on.get("location")), (303, Some("/demo/")));
    let cookie = on.get("set-cookie").unwrap();
    assert!(cookie.starts_with("moi-demo=on; Path=/;") && cookie.contains("HttpOnly"), "{cookie}");
    let off = ask("GET", "/demo/end", &[ON]);
    assert_eq!((off.status, off.get("location")), (303, Some("/demo/start")));
    assert!(off.get("set-cookie").unwrap().contains("Max-Age=0"));
    assert_eq!(ask("DELETE", "/demo/apps", &[ON]).status, 405);
}

#[test]
fn a_page_loads_files_that_are_there_and_nothing_from_elsewhere() {
    let page = body(&ask("GET", "/demo/", &[ON]));
    assert!(!page.contains("{base}") && !page.contains("{version}"));
    for part in page.split('"').filter(|p| p.starts_with("/demo/")) {
        let r = ask("GET", part, &[]);
        assert_eq!(r.status, 200, "{part}");
    }
    assert!(!page.contains("https://"), "{page}");
    let policy = ask("GET", "/demo/", &[ON]).get("content-security-policy").unwrap().to_string();
    assert!(policy.contains("default-src 'none'") && policy.contains("script-src 'self';"), "{policy}");
    assert!(!policy.contains("unsafe-eval") && !policy.contains("style-src 'self' 'unsafe"), "{policy}");
}

#[test]
fn a_file_is_kept_a_year_under_its_own_moi_only() {
    let v = web::version();
    let r = ask("GET", &format!("/demo/app/{v}/app.js"), &[("accept-encoding", "br, gzip")]);
    assert_eq!((r.status, r.get("content-encoding")), (200, Some("gzip")));
    assert!(r.get("cache-control").unwrap().contains("immutable"));
    let plain = ask("GET", &format!("/demo/app/{v}/app.js"), &[]);
    assert_eq!(plain.get("content-encoding"), None);
    assert!(body(&plain).contains("export const go") && !body(&plain).contains("\n//"), "served without its comments");
    let old = ask("GET", "/demo/app/0123456789ab/app.js", &[]);
    assert_eq!((old.status, old.get("cache-control")), (200, Some("no-store")));
    // a name that is no file of the app is a page of it, never a file of the server
    for path in ["/demo/app/x/../../etc/passwd", "/demo/app/x/secrets.toml", "/demo/app/x/web.rs"] {
        assert_eq!(ask("GET", path, &[]).get("location"), Some("/demo/start"), "{path}");
    }
}

#[test]
fn the_service_worker_and_the_manifest_keep_to_the_demo() {
    let w = ask("GET", "/demo/sw.js", &[]);
    assert_eq!(w.get("service-worker-allowed"), Some("/demo/"));
    let text = body(&w);
    assert!(!["{base}", "{scope}", "{version}", "{files}"].iter().any(|x| text.contains(x)), "{text}");
    assert!(text.contains(r#""/demo/app/"#) && !text.contains(r#""/app/"#), "{text}");
    let m: serde_json::Value = serde_json::from_str(&body(&ask("GET", "/demo/manifest.webmanifest", &[]))).unwrap();
    assert_eq!((m["scope"].as_str(), m["start_url"].as_str()), (Some("/demo/"), Some("/demo/")));
    for icon in m["icons"].as_array().unwrap() {
        assert_eq!(ask("GET", icon["src"].as_str().unwrap(), &[]).status, 200);
    }
}

/// What the design allows (ARCHITECTURE.md § The app, Limits).
#[test]
fn the_app_is_small() {
    let sizes = web::sizes();
    let of = |pick: &dyn Fn(&str) -> bool| sizes.iter().filter(|(n, _)| pick(n)).map(|(_, b)| b).sum::<usize>();
    let demo = ["demo.js", "demo.css", "scenes.js", "world.js", "shell.js"];
    let app = of(&|n| {
        (n.ends_with(".js") || n.ends_with(".css")) && !n.contains('/') && n != "terminal.js" && !demo.contains(&n)
    });
    assert!(app <= 120_000, "scripts and styles without Terminal: {app} bytes");
    let terminal = of(&|n| n.starts_with("xterm/") || n == "terminal.js");
    assert!(terminal <= 350_000, "Terminal's own: {terminal} bytes");
    assert!(of(&|n| n == "pictures.bin") <= 40_000, "the pictures");
    for sky in ["television-day.webp", "television-night.webp"] {
        assert!(of(&|n| n == sky || n == "television.json") <= 60_000, "the television that opens moi, {sky}");
    }
}

/// An iPhone puts moi on its Home Screen by the manifest: on the page that sets a device up, the setup goes
/// on from there.
#[test]
fn the_home_screen_goes_on_with_the_setup() {
    let page = web::setup("a1B2c3D4e5", 200);
    let text = String::from_utf8(page.body).unwrap();
    assert!(text.contains("/manifest.webmanifest?setup=a1B2c3D4e5"), "{text}");
    let of = |setup: &str| {
        let mut req = Request { method: "GET".into(), path: "/manifest.webmanifest".into(), ..Request::default() };
        req.query.insert("setup".into(), setup.into());
        let r = web::served(&req, "").unwrap();
        serde_json::from_slice::<serde_json::Value>(&r.body).unwrap()["start_url"].clone()
    };
    assert_eq!(of("a1B2c3D4e5"), "/setup/a1B2c3D4e5");
    for bad in ["", "x", "https://example.com/abcdef", "../../abcdefgh", "a\"b<script>c"] {
        assert_eq!(of(bad), "/", "{bad}");
        assert!(!String::from_utf8(web::setup(bad, 200).body).unwrap().contains("?setup="), "{bad}");
    }
}
