//! What moi's tools show in the chat (MCP Apps): one small page per tool's answer, served as a
//! `ui://` resource.
//!
//! Spec: ARCHITECTURE.md § The connector (In the chat).

use serde_json::{Value, json};

/// The widgets, as `resources/list` gives them.
pub fn list() -> Vec<Value> {
    Vec::new()
}

/// A widget, as `resources/read` gives it.
pub fn read(uri: &str) -> Option<Value> {
    let _ = uri;
    None.map(|v: Value| json!(v))
}
