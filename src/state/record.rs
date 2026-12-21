//! A record of `moi.db` that is loaded, worked on and saved whole, by more than one writer.
//!
//! Spec: ARCHITECTURE.md § Snapshot (moi.db, "No writer writes over another").

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::db::Db;

/// What a record held in `moi.db` when it was loaded: a save compares it with what is there then,
/// and where another thread or process has written in between, only what this writer changed goes
/// on top of theirs. A record that was never loaded has none, and is saved as it is.
///
/// It is no part of the record: two records are equal whatever their bases, and it is never stored.
#[derive(Default)]
pub struct Base(Mutex<Option<String>>);

impl Base {
    fn get(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set(&self, text: String) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
    }
}

impl Clone for Base {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.get()))
    }
}

impl PartialEq for Base {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Base {}

impl std::fmt::Debug for Base {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Base")
    }
}

fn text_of<T: Serialize>(record: &T) -> String {
    serde_json::to_string(record).unwrap_or_default()
}

/// Load the record under `key`, with what it held (`base` of the record, through `based`).
pub fn load<T: DeserializeOwned + Serialize + Default>(db: &Db, key: &str, based: impl Fn(&T) -> &Base) -> T {
    let stored = db.setting(key);
    let record: Option<T> = stored.as_deref().and_then(|text| serde_json::from_str(text).ok());
    match (record, stored) {
        (Some(record), Some(text)) => {
            based(&record).set(text);
            record
        }
        // nothing stored, or nothing this moi understands: the record starts empty, from empty
        _ => {
            let record = T::default();
            based(&record).set(text_of(&record));
            record
        }
    }
}

/// Save `record` under `key`; an empty one unsets the key. Read and written in one transaction
/// ([`Db::change_setting`]): where the key holds something else than the record's base, another
/// writer saved since the load, and the two are merged ([`merge`]) so that neither's change is lost.
pub fn save<T: DeserializeOwned + Serialize + Default + PartialEq>(db: &Db, key: &str, record: &T, base: &Base) {
    let empty = text_of(&T::default());
    let mine = text_of(record);
    let from = base.get();
    let mut written = mine.clone();
    db.change_setting(key, |current| {
        let current = current.map_or_else(|| empty.clone(), str::to_string);
        if let Some(from) = from.as_deref().filter(|from| *from != current) {
            let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
            let merged = merge(&parse(from), &parse(&mine), &parse(&current)).to_string();
            // what the merge made is saved only if it is still such a record
            if let Ok(record) = serde_json::from_str::<T>(&merged) {
                written = text_of(&record);
            }
        }
        (written != empty).then(|| written.clone())
    });
    base.set(written);
}

/// What tells two elements of a list apart: an object's name, a pair's first part, a value itself.
fn identity(element: &Value) -> String {
    match element {
        Value::Object(fields) => ["name", "hostname", "domain"]
            .iter()
            .find_map(|key| fields.get(*key).and_then(Value::as_str))
            .map_or_else(|| element.to_string(), str::to_string),
        Value::Array(parts) => parts.first().map_or_else(String::new, |first| first.to_string()),
        other => other.to_string(),
    }
}

/// `mine` and `theirs` both come from `base`: what each changed, in one value. A field or an element
/// only one of them changed is the changed one; where both changed the same one, objects are merged
/// field by field, lists element by element (by [`identity`]; by value where that does not tell the
/// elements apart), and for anything else `mine` stands, being the later.
pub fn merge(base: &Value, mine: &Value, theirs: &Value) -> Value {
    if mine == base {
        return theirs.clone();
    }
    if theirs == base || mine == theirs {
        return mine.clone();
    }
    match (mine, theirs) {
        (Value::Object(m), Value::Object(t)) => {
            let none = serde_json::Map::new();
            let b = base.as_object().unwrap_or(&none);
            let mut out = serde_json::Map::new();
            // theirs first, then what only mine has: a struct's fields come out in their own order anyway
            for key in t.keys().chain(m.keys().filter(|key| !t.contains_key(*key))) {
                let of = |fields: &serde_json::Map<String, Value>| fields.get(key).cloned();
                if let Some(value) = merge_present(of(b), of(m), of(t), false) {
                    out.insert(key.clone(), value);
                }
            }
            Value::Object(out)
        }
        (Value::Array(m), Value::Array(t)) => {
            let none = Vec::new();
            let b = base.as_array().unwrap_or(&none);
            // a pair of two kinds (a reason and its time) is one value, not a list
            let kind = |element: &Value| std::mem::discriminant(element);
            if [m, t].iter().any(|list| list.windows(2).any(|two| kind(&two[0]) != kind(&two[1]))) {
                return mine.clone();
            }
            let told_apart = [b, m, t]
                .iter()
                .all(|list| list.iter().map(identity).collect::<BTreeSet<String>>().len() == list.len());
            // elements that share a name (events) are told apart by all they hold
            let id = |element: &Value| if told_apart { identity(element) } else { element.to_string() };
            let find = |list: &[Value], wanted: &str| list.iter().find(|e| id(e) == wanted).cloned();
            let mut out = Vec::new();
            // theirs in their order, then what mine added
            for element in t.iter().chain(m.iter().filter(|e| find(t, &id(e)).is_none())) {
                let wanted = id(element);
                if let Some(value) = merge_present(find(b, &wanted), find(m, &wanted), find(t, &wanted), true) {
                    out.push(value);
                }
            }
            Value::Array(out)
        }
        _ => mine.clone(),
    }
}

/// [`merge`] for a field or an element that may be absent on any side: `None` is "not there". An
/// `element` of a list that is itself a list is a pair (a name and its address): one value.
fn merge_present(base: Option<Value>, mine: Option<Value>, theirs: Option<Value>, element: bool) -> Option<Value> {
    if mine == base {
        return theirs;
    }
    if theirs == base {
        return mine;
    }
    match (mine, theirs) {
        (Some(mine), Some(_)) if element && mine.is_array() => Some(mine),
        (Some(mine), Some(theirs)) => Some(merge(&base.unwrap_or(Value::Null), &mine, &theirs)),
        // one took it away and the other changed it: the later, mine, stands
        (mine, _) => mine,
    }
}
