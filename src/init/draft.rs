//! The configuration `moi init` is working on: `moi.toml` as a table that questions change, written
//! back in one fixed order (ARCHITECTURE.md § Init, "The file init writes").

use std::path::Path;

use toml::{Table, Value};

use crate::config::{Diagnostic, Loaded, Paths};
use crate::error::Error;
use crate::host::Host;

/// The sections in the order they are written, with the line that introduces each.
const ORDER: [(&str, &str); 16] = [
    ("server", "this server, and what was found here that you chose to keep"),
    ("state", ""),
    ("capture", "what a snapshot records"),
    ("data", "what could be downloaded or built again: never backed up, never reported"),
    ("context", "the description of this server for AI assistants"),
    ("audit", ""),
    ("checks", "health checks"),
    ("heal", "what moi repairs by itself"),
    ("boot", "what moi starts after a boot, and proves afterwards"),
    ("firewall", "the firewall: moi applies its rules files at boot"),
    ("monitors", "Uptime Kuma"),
    ("backup", "backups"),
    ("restore", ""),
    ("ssh", "SSH to this server from anywhere (`moi ssh up`)"),
    ("devbox", "the devbox VM (`moi devbox up`)"),
    ("", ""),
];

/// `moi.toml` while it is being answered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub table: Table,
}

impl Draft {
    /// The file as it is; empty when there is none. `Err` with the text when it is not TOML at all.
    pub fn read(host: &dyn Host, path: &Path) -> Result<Self, String> {
        match host.read_to_string(path) {
            Ok(text) => text.parse::<Table>().map(|table| Self { table }).map_err(|e| e.message().to_string()),
            Err(_) => Ok(Self::default()),
        }
    }

    /// The value at a path as diagnostics write it (`checks.storage.mounts`, `heal[2].name`).
    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut parts = parts(path).into_iter();
        let Some(Part::Key(first)) = parts.next() else { return None };
        let mut at = self.table.get(&first)?;
        for part in parts {
            at = match part {
                Part::Key(key) => at.as_table()?.get(&key)?,
                Part::Index(index) => at.as_array()?.get(index)?,
            };
        }
        Some(at)
    }

    pub fn str(&self, path: &str) -> Option<&str> {
        self.get(path).and_then(Value::as_str)
    }

    pub fn has(&self, path: &str) -> bool {
        self.get(path).is_some()
    }

    /// The strings of a list; empty when it is not there.
    pub fn list(&self, path: &str) -> Vec<String> {
        self.get(path)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }

    /// The tables of a list of tables (`heal`, `checks.services.http`).
    pub fn tables(&self, path: &str) -> Vec<Table> {
        self.get(path)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|v| v.as_table().cloned()).collect())
            .unwrap_or_default()
    }

    /// Set the value at a path, making the tables on the way.
    pub fn set(&mut self, path: &str, value: impl Into<Value>) {
        let mut root = Value::Table(std::mem::take(&mut self.table));
        put(&mut root, &parts(path), value.into());
        if let Value::Table(table) = root {
            self.table = table;
        }
    }

    /// Set it unless something is there already: a proposal never replaces an answer.
    pub fn propose(&mut self, path: &str, value: impl Into<Value>) {
        if !self.has(path) {
            self.set(path, value);
        }
    }

    /// Make the section exist (a section that is there switches its feature on).
    pub fn section(&mut self, path: &str) {
        if !self.has(path) {
            self.set(path, Value::Table(Table::new()));
        }
    }

    /// Take the value at a path out; `true` when it was there.
    pub fn remove(&mut self, path: &str) -> bool {
        let mut root = Value::Table(std::mem::take(&mut self.table));
        let there = take(&mut root, &parts(path));
        if let Value::Table(table) = root {
            self.table = table;
        }
        there
    }

    /// Move a value to another key (a typo put right); `true` when it was there.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let Some(value) = self.get(from).cloned() else { return false };
        self.remove(from);
        self.set(to, value);
        true
    }

    /// The file's text: a header, then the sections in a fixed order, each introduced by a line.
    pub fn text(&self) -> String {
        let mut out = String::from(
            "# moi.toml: how moi runs this server. Written by `moi init`, which is also how to change it:\n# run it again, pick a section, answer. `moi config check` prints every setting with its default.\n",
        );
        let known: Vec<&str> = ORDER.iter().map(|(name, _)| *name).collect();
        let mut names: Vec<&str> = known.iter().copied().filter(|name| self.table.contains_key(*name)).collect();
        names.extend(self.table.keys().map(String::as_str).filter(|name| !known.contains(name)));
        for name in names {
            let mut one = Table::new();
            one.insert(name.to_string(), self.table[name].clone());
            let body = toml::to_string(&one).unwrap_or_default();
            if body.trim().is_empty() {
                continue;
            }
            let about = ORDER.iter().find(|(n, _)| *n == name).map_or("", |(_, about)| about);
            out.push('\n');
            if !about.is_empty() {
                out.push_str(&format!("# {about}\n"));
            }
            out.push_str(&body);
        }
        out
    }

    /// Whether moi accepts this configuration, with the secrets that are on the machine.
    pub fn check(&self, host: &dyn Host, paths: &Paths) -> Result<Loaded, Vec<Diagnostic>> {
        match crate::config::load_text(host, paths, &self.text()) {
            Ok(loaded) => Ok(loaded),
            Err(Error::ConfigInvalid(problems)) => Err(problems),
            Err(other) => Err(vec![Diagnostic::file_level(&paths.config, other.to_string())]),
        }
    }
}

/// One step of a path: a key, or a place in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Key(String),
    Index(usize),
}

/// A path as diagnostics write it: `a.b`, `heal[2].name`, `data.fungible_reason."/var/lib/x"`.
fn parts(path: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut key = String::new();
    let mut chars = path.chars().peekable();
    let push = |key: &mut String, out: &mut Vec<Part>| {
        if !key.is_empty() {
            out.push(Part::Key(std::mem::take(key)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '.' => push(&mut key, &mut out),
            '"' => {
                key.extend(chars.by_ref().take_while(|c| *c != '"'));
                out.push(Part::Key(std::mem::take(&mut key)));
            }
            '[' => {
                push(&mut key, &mut out);
                let digits: String = chars.by_ref().take_while(|c| *c != ']').collect();
                out.push(Part::Index(digits.parse().unwrap_or(usize::MAX)));
            }
            c => key.push(c),
        }
    }
    push(&mut key, &mut out);
    out
}

fn put(at: &mut Value, parts: &[Part], value: Value) {
    match parts.split_first() {
        None => *at = value,
        Some((Part::Key(key), rest)) => {
            if !at.is_table() {
                *at = Value::Table(Table::new());
            }
            if let Some(table) = at.as_table_mut() {
                put(table.entry(key.clone()).or_insert_with(|| Value::Table(Table::new())), rest, value);
            }
        }
        Some((Part::Index(index), rest)) => {
            if let Some(item) = at.as_array_mut().and_then(|items| items.get_mut(*index)) {
                put(item, rest, value);
            }
        }
    }
}

fn take(at: &mut Value, parts: &[Part]) -> bool {
    match parts {
        [] => false,
        [Part::Key(key)] => at.as_table_mut().is_some_and(|table| table.remove(key).is_some()),
        [Part::Index(index)] => at.as_array_mut().is_some_and(|items| {
            let there = *index < items.len();
            if there {
                items.remove(*index);
            }
            there
        }),
        [Part::Key(key), rest @ ..] => {
            at.as_table_mut().and_then(|table| table.get_mut(key)).is_some_and(|next| take(next, rest))
        }
        [Part::Index(index), rest @ ..] => {
            at.as_array_mut().and_then(|items| items.get_mut(*index)).is_some_and(|next| take(next, rest))
        }
    }
}

/// A list of strings as a TOML value.
pub fn strings<S: AsRef<str>>(items: &[S]) -> Value {
    Value::Array(items.iter().map(|item| Value::String(item.as_ref().to_string())).collect())
}

/// An inline table from `(key, value)` pairs.
pub fn table(pairs: &[(&str, Value)]) -> Value {
    Value::Table(pairs.iter().map(|(key, value)| ((*key).to_string(), value.clone())).collect())
}
