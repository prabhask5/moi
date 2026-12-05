//! A reader for the plain YAML that configuration files of other programs are written in (Traefik's
//! static and dynamic files): block mappings and sequences, flow sequences and mappings on one line,
//! plain, single- and double-quoted scalars, comments. Anchors, tags, multi-line scalars and multiple
//! documents are not read: such a node comes back as a string, or is left out.
//!
//! Spec: ARCHITECTURE.md § Checks (Edge from Traefik). Why not a crate: the YAML crates are either
//! unmaintained or large, and moi reads a handful of keys from files of a known shape; what it cannot
//! read is reported as nothing found, never as a crash.

use serde_json::{Map, Value};

/// One significant line: its indentation and its text without the comment.
struct Line<'a> {
    indent: usize,
    text: &'a str,
}

/// Parse a document. Anything unreadable yields `Value::Null` for that node.
pub fn parse(src: &str) -> Value {
    let lines: Vec<Line<'_>> = src
        .lines()
        .take_while(|l| !l.starts_with("---") || l.trim() == "---")
        .filter(|l| l.trim() != "---")
        .filter_map(|l| {
            let text = strip_comment(l).trim_end();
            let trimmed = text.trim_start();
            if trimmed.is_empty() {
                return None;
            }
            Some(Line { indent: text.len() - trimmed.len(), text: trimmed })
        })
        .collect();
    let mut at = 0;
    let indent = lines.first().map_or(0, |l| l.indent);
    block(&lines, &mut at, indent)
}

/// Everything before a ` #` (or a leading `#`) that is not inside quotes.
fn strip_comment(line: &str) -> &str {
    let (mut single, mut double) = (false, false);
    let mut previous = ' ';
    for (i, c) in line.char_indices() {
        match c {
            '\'' if !double => single = !single,
            '"' if !single && previous != '\\' => double = !double,
            '#' if !single && !double && (i == 0 || previous.is_whitespace()) => return &line[..i],
            _ => {}
        }
        previous = c;
    }
    line
}

fn block(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Value {
    let Some(first) = lines.get(*at) else { return Value::Null };
    if first.text == "-" || first.text.starts_with("- ") {
        sequence(lines, at, indent)
    } else {
        mapping(lines, at, indent)
    }
}

fn sequence(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Value {
    let mut items = Vec::new();
    while let Some(line) = lines.get(*at) {
        if line.indent != indent || !(line.text == "-" || line.text.starts_with("- ")) {
            break;
        }
        let rest = line.text[1..].trim_start();
        *at += 1;
        if rest.is_empty() {
            items.push(child(lines, at, indent));
        } else if key_value(rest).is_some() {
            // `- key: value` starts a mapping whose keys line up with `key`
            let inner = indent + (line.text.len() - rest.len());
            let mut map = Map::new();
            entry(rest, lines, at, inner, &mut map);
            if let Value::Object(more) = mapping(lines, at, inner) {
                map.extend(more);
            }
            items.push(Value::Object(map));
        } else {
            items.push(scalar_or_flow(rest));
        }
    }
    Value::Array(items)
}

fn mapping(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Value {
    let mut map = Map::new();
    while let Some(line) = lines.get(*at) {
        if line.indent != indent || line.text.starts_with("- ") || line.text == "-" {
            break;
        }
        *at += 1;
        if !entry(line.text, lines, at, indent, &mut map) {
            // not `key: value`: skip what hangs below it
            while lines.get(*at).is_some_and(|l| l.indent > indent) {
                *at += 1;
            }
        }
    }
    Value::Object(map)
}

/// One `key: value` (value on the line, or the block below). `false` when the text is not one.
fn entry(text: &str, lines: &[Line<'_>], at: &mut usize, indent: usize, map: &mut Map<String, Value>) -> bool {
    let Some((key, value)) = key_value(text) else { return false };
    let value = if value.is_empty() { child(lines, at, indent) } else { scalar_or_flow(value) };
    map.insert(key, value);
    true
}

/// The block under a key or a `-`: more indented, or a sequence at the same indentation under a key.
fn child(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Value {
    match lines.get(*at) {
        Some(next) if next.indent > indent => block(lines, at, next.indent),
        Some(next) if next.indent == indent && (next.text.starts_with("- ") || next.text == "-") => {
            sequence(lines, at, indent)
        }
        _ => Value::Null,
    }
}

/// `key: rest` with the key unquoted; `None` when the text has no mapping colon.
fn key_value(text: &str) -> Option<(String, &str)> {
    let (key, rest) = if let Some(quote) = text.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let end = text[1..].find(quote)? + 1;
        let rest = text[end + 1..].trim_start().strip_prefix(':')?;
        (text[1..end].to_string(), rest)
    } else {
        let mut colon = None;
        for (i, c) in text.char_indices() {
            if c == ':' && text[i + 1..].chars().next().is_none_or(char::is_whitespace) {
                colon = Some(i);
                break;
            }
            if matches!(c, '[' | '{' | '"' | '\'') && i == 0 {
                return None;
            }
        }
        let colon = colon?;
        (text[..colon].trim().to_string(), &text[colon + 1..])
    };
    Some((key, rest.trim()))
}

/// A value written on its key's line: a flow collection or quoted string, else the whole text (a plain
/// scalar outside a collection may hold commas: `Host(`a`, `b`)`).
fn scalar_or_flow(text: &str) -> Value {
    if !text.starts_with(['[', '{', '"', '\'']) {
        return Value::String(text.to_string());
    }
    let mut chars = text.char_indices().peekable();
    flow(text, &mut chars).unwrap_or_else(|| Value::String(text.to_string()))
}

type Chars<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

fn skip_space(chars: &mut Chars<'_>) {
    while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
        chars.next();
    }
}

/// A flow node: `[a, b]`, `{a: b}`, a quoted string or a plain scalar up to `,`, `]` or `}`.
fn flow(text: &str, chars: &mut Chars<'_>) -> Option<Value> {
    skip_space(chars);
    match chars.peek().copied()? {
        (_, '[') => {
            chars.next();
            let mut items = Vec::new();
            loop {
                skip_space(chars);
                match chars.peek()? {
                    (_, ']') => {
                        chars.next();
                        return Some(Value::Array(items));
                    }
                    (_, ',') => {
                        chars.next();
                    }
                    _ => items.push(flow(text, chars)?),
                }
            }
        }
        (_, '{') => {
            chars.next();
            let mut map = Map::new();
            loop {
                skip_space(chars);
                match chars.peek()? {
                    (_, '}') => {
                        chars.next();
                        return Some(Value::Object(map));
                    }
                    (_, ',') => {
                        chars.next();
                    }
                    _ => {
                        let Value::String(key) = flow_scalar(text, chars, true)? else { return None };
                        skip_space(chars);
                        if chars.peek().is_some_and(|(_, c)| *c == ':') {
                            chars.next();
                            let value = flow(text, chars)?;
                            map.insert(key, value);
                        } else {
                            map.insert(key, Value::Null);
                        }
                    }
                }
            }
        }
        _ => flow_scalar(text, chars, false),
    }
}

fn flow_scalar(text: &str, chars: &mut Chars<'_>, key: bool) -> Option<Value> {
    let (start, c) = chars.peek().copied()?;
    if c == '"' || c == '\'' {
        chars.next();
        let mut out = String::new();
        while let Some((_, c2)) = chars.next() {
            if c2 == c {
                if c == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') {
                    chars.next();
                    out.push('\'');
                    continue;
                }
                return Some(Value::String(out));
            }
            if c == '"' && c2 == '\\' {
                match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
                continue;
            }
            out.push(c2);
        }
        return None;
    }
    let mut end = text.len();
    while let Some(&(i, c2)) = chars.peek() {
        if matches!(c2, ',' | ']' | '}') || (key && c2 == ':') {
            end = i;
            break;
        }
        chars.next();
    }
    let plain = text[start..end].trim();
    Some(Value::String(plain.to_string()))
}
