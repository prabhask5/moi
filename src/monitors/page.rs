//! The status page moi makes in Uptime Kuma: once, when there is none with its slug, and never
//! touched again (ARCHITECTURE.md § Alerts (The status page)). From then on it is the owner's page.

use serde_json::{Value, json};

use super::Inventory;
use super::kuma::Kuma;
use std::collections::BTreeMap;

/// The slug of moi's page: `/status/moi` in Kuma.
pub const SLUG: &str = "moi";
/// The setting in `moi.db` that says moi made the page with [`SLUG`]: how `moi uninstall` knows its own.
pub const MADE: &str = "monitors.page";

/// What the owner said the page should say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub description: String,
    pub footer: String,
    /// The public name the page is the first page of, when it has one (Kuma's "Domain Names").
    pub domain: Option<String>,
}

/// The only paths a public name of the page lets through: the page itself, what it loads and what it
/// asks. Kuma's sign-in, its dashboard and its socket are not among them.
pub fn paths() -> Vec<String> {
    let mut paths: Vec<String> = [
        "/",
        "/assets",
        "/icon.svg",
        "/favicon.ico",
        "/apple-touch-icon.png",
        "/icon-192x192.png",
        "/icon-512x512.png",
        "/api/entry-page",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    paths.push(format!("/api/status-page/{SLUG}"));
    paths.push(format!("/api/status-page/heartbeat/{SLUG}"));
    paths
}

/// The page's look: plain and calm, the fonts of the visitor's own system, light or dark as their
/// device is set (Kuma's theme `auto` puts `.dark` on the page), one column on a phone. Nothing in it
/// loads anything: no font, no image, no address.
pub const CSS: &str = r#"/* The status page moi made. It is yours: change it under Edit Status Page. */
body {
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  background: #f6f7f8;
  color: #1f2328;
  line-height: 1.5;
}
.dark body, body.dark {
  background: #0f1113;
  color: #d5d9de;
}
.container {
  max-width: 760px;
}
h1, h2, h3, .title-flex {
  font-weight: 600;
  letter-spacing: 0;
}
.shadow-box {
  box-shadow: none !important;
  border: 1px solid rgba(127, 127, 127, 0.25);
  border-radius: 10px;
}
.overall-status {
  font-size: 1.15rem;
  font-weight: 500;
}
.group-title {
  font-size: 0.85rem;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  opacity: 0.7;
}
.item-name {
  font-weight: 500;
  overflow-wrap: anywhere;
}
footer {
  font-size: 0.9rem;
}
footer, .refresh-info {
  color: #4b5259;
  opacity: 1 !important;
}
.dark footer, .dark .refresh-info {
  color: #aab1b9;
}
.hp-bar-big .beat.empty {
  background-color: #c5cad0 !important;
}
.dark .hp-bar-big .beat.empty {
  background-color: #4a5058 !important;
}
@media (max-width: 600px) {
  .container {
    padding-left: 12px;
    padding-right: 12px;
  }
  h1 {
    font-size: 1.5rem;
  }
  .shadow-box {
    padding: 10px !important;
  }
}
@media (prefers-reduced-motion: reduce) {
  * {
    animation: none !important;
    transition: none !important;
  }
}
"#;

/// The groups of a new page: the server's own monitors first, then what runs on it. Only monitors
/// of moi's, in Kuma's order; the watchdog is not a thing visitors need.
pub fn groups(inventory: &Inventory, owners: &BTreeMap<i64, String>) -> Vec<(String, Vec<i64>)> {
    let apps = |owner: &str| owner.starts_with("container:") || owner.starts_with("service:");
    let mut server = Vec::new();
    let mut services = Vec::new();
    for monitor in &inventory.monitors {
        match owners.get(&monitor.id) {
            Some(owner) if owner == super::WATCHDOG => {}
            Some(owner) if apps(owner) => services.push(monitor.id),
            Some(_) => server.push(monitor.id),
            None => {}
        }
    }
    [("Server", server), ("Services", services)]
        .into_iter()
        .filter(|(_, monitors)| !monitors.is_empty())
        .map(|(name, monitors)| (name.to_string(), monitors))
        .collect()
}

/// The page's settings as Kuma's editor saves them. Every field of both lines of Kuma is sent: 2.x
/// refuses a page without `analyticsType`, and 1.23 reads the ones it knows.
fn settings(page: &Page) -> Value {
    json!({
        "slug": SLUG,
        "title": page.title,
        "description": page.description,
        "icon": "/icon.svg",
        "theme": "auto",
        "published": true,
        "showTags": false,
        "domainNameList": page.domain.iter().collect::<Vec<_>>(),
        "customCSS": CSS,
        "footerText": page.footer,
        "showPoweredBy": false,
        "showCertificateExpiry": false,
        "showOnlyLastHeartbeat": false,
        "autoRefreshInterval": 300,
        "googleAnalyticsId": null,
        "analyticsId": null,
        "analyticsScriptUrl": null,
        "analyticsType": null,
        "rssTitle": null,
    })
}

/// Make the page, unless one with the slug is there: `false` then, and nothing was changed. A page is
/// known by its slug and nothing else, and one that exists is never written to, whoever made it.
pub fn make(kuma: &mut Kuma, page: &Page, groups: &[(String, Vec<i64>)]) -> Result<bool, String> {
    if kuma.status_page(SLUG)?.is_some() {
        return Ok(false);
    }
    kuma.add_status_page(&page.title, SLUG)?;
    let groups: Vec<Value> = groups
        .iter()
        .map(|(name, monitors)| {
            json!({ "name": name, "monitorList": monitors.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>() })
        })
        .collect();
    kuma.save_status_page(SLUG, &settings(page), &json!(groups))?;
    Ok(true)
}
