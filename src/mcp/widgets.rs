//! What moi shows in the chat (MCP Apps): one page, served as the `ui://` resource that `moi_board`
//! alone names. It lists every call of moi's tools with what went in and what came out, asks
//! `moi_board_feed` for what is new, and changes in place. The pages' own stylesheet and prints come
//! first, so the chat has the pages' look.
//!
//! Spec: ARCHITECTURE.md § The connector (In the chat).

use serde_json::{Value, json};

/// The widget's address.
pub const URI: &str = "ui://moi/board.html";

/// What MCP Apps names a page of this kind.
pub const MIME: &str = "text/html;profile=mcp-app";

/// The page: everything inline, nothing loaded from anywhere.
#[must_use]
pub fn page() -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>moi</title><style>{}{}</style></head><body><div id=\"w\" aria-live=\"polite\"></div><script type=\"module\">const PRINTS=\"{}\",PICTURES={};{}{}{}</script></body></html>",
        include_str!("assets/moi.css"),
        include_str!("assets/widget.css"),
        super::b64::encode(include_bytes!("assets/prints.bin")),
        super::prints::tables(),
        crate::web::bare(include_str!("assets/prints.js")),
        include_str!("assets/scenes.js"),
        include_str!("assets/widget.js")
    )
}

/// The widgets, as `resources/list` gives them.
#[must_use]
pub fn list() -> Vec<Value> {
    vec![json!({
        "uri": URI,
        "name": "moi's list",
        "description": "Every call of moi's tools in this chat, with its input and output: what moi read, plans, what waits for the user, changes made, commands run as root",
        "mimeType": MIME
    })]
}

/// A widget, as `resources/read` gives it.
#[must_use]
pub fn read(uri: &str) -> Option<Value> {
    (uri == URI).then(|| {
        json!({ "contents": [ {
            "uri": URI,
            "mimeType": MIME,
            "text": page(),
            "_meta": { "ui": { "prefersBorder": false, "csp": { "connectDomains": [], "resourceDomains": [] } } }
        } ] })
    })
}
