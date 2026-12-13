//! `moi.toml` changed as text: one setting put in its place, everything else left byte for byte as it
//! was, comments included (ARCHITECTURE.md § Init (Changing a setting)).
//!
//! The file is the owner's to read, so it is never written out again from what was parsed: a value
//! is replaced where it stands, a new one goes under its section's header, and a section that is not
//! there is added at the end.

use std::ops::Range;
use std::path::Path;

use toml::de::{DeTable, DeValue};

use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;

/// Where the value of `section.key` stands, if it is written.
fn value_span(text: &str, section: &str, key: &str) -> Option<Range<usize>> {
    let doc = DeTable::parse(text).ok()?;
    let mut table = doc.get_ref();
    for part in section.split('.').filter(|p| !p.is_empty()) {
        let (_, value) = table.iter().find(|(k, _)| k.get_ref().as_ref() == part)?;
        match value.get_ref() {
            DeValue::Table(inner) => table = inner,
            _ => return None,
        }
    }
    table.iter().find(|(k, _)| k.get_ref().as_ref() == key).map(|(_, v)| v.span())
}

/// Where the value of `section.key` stands in `text`, if it is written there.
pub fn has(text: &str, section: &str, key: &str) -> Option<Range<usize>> {
    value_span(text, section, key)
}

/// `text` with the header of `[section]`, where it has none.
pub fn section(text: &str, section: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if section_lines(&lines, section).is_some() {
        return text.to_string();
    }
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{gap}[{section}]\n")
}

/// A line without its comment and blanks: `[ backup ]  # x` is `[backup]`.
fn bare(line: &str) -> String {
    line.split('#').next().unwrap_or_default().trim().replace(' ', "")
}

/// The lines of a section: its header's index, and the index after its last line.
fn section_lines(lines: &[&str], section: &str) -> Option<(usize, usize)> {
    let header = lines.iter().position(|l| bare(l) == format!("[{section}]"))?;
    let end = lines
        .iter()
        .skip(header + 1)
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |n| header + 1 + n);
    Some((header, end))
}

fn joined(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// `text` with `key = value` in `[section]` (`value` is TOML: `"name"`, `true`, `["a", "b"]`). A value
/// that is written is replaced where it stands; a commented line of the key (`# key = …`) becomes the
/// live one; otherwise the line goes under the header, and a section that is not there is added at the
/// end.
pub fn set(text: &str, section: &str, key: &str, value: &str) -> String {
    if let Some(span) = value_span(text, section, key) {
        return format!("{}{value}{}", &text[..span.start], &text[span.end..]);
    }
    let lines: Vec<&str> = text.lines().collect();
    let line = format!("{key} = {value}");
    let Some((header, end)) = section_lines(&lines, section) else {
        let gap = if text.is_empty() || text.ends_with("\n\n") {
            ""
        } else if text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return format!("{text}{gap}[{section}]\n{line}\n");
    };
    let mut out: Vec<String> = lines.iter().map(ToString::to_string).collect();
    let commented = (header + 1..end).find(|&i| {
        let rest = lines[i].trim_start();
        rest.starts_with('#')
            && rest
                .trim_start_matches('#')
                .trim_start()
                .strip_prefix(key)
                .is_some_and(|r| r.trim_start().starts_with('='))
    });
    match commented {
        Some(i) => out[i] = line,
        None => {
            // after what the section holds, before the blank lines and comments that lead to the next one
            let last = (header..end)
                .rev()
                .find(|&i| {
                    let rest = lines[i].trim();
                    !rest.is_empty() && !rest.starts_with('#')
                })
                .unwrap_or(header);
            out.insert(last + 1, line);
        }
    }
    joined(&out)
}

/// `text` with `key = value` in the entry of an array of tables (`[[heal]]`) whose `name` is `name`:
/// replaced where it is written, else the line goes under the entry's `name`. `None` when there is
/// no such entry.
pub fn set_in_entry(text: &str, array: &str, name: &str, key: &str, value: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let header = format!("[[{array}]]");
    let starts: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].trim_start().starts_with(&header)).collect();
    let named = |i: usize| {
        let rest = lines[i].trim_start();
        rest.strip_prefix("name")
            .and_then(|r| r.trim_start().strip_prefix('='))
            .is_some_and(|v| v.split('#').next().unwrap_or_default().trim().trim_matches(['"', '\'']) == name)
    };
    let is_key = |i: usize| lines[i].trim_start().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='));
    for &start in &starts {
        // the entry ends at the next table header
        let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with('[')).unwrap_or(lines.len());
        let Some(name_line) = (start + 1..end).find(|&i| named(i)) else { continue };
        let mut out: Vec<String> = lines.iter().map(ToString::to_string).collect();
        let line = format!("{key} = {value}");
        match (start + 1..end).find(|&i| is_key(i)) {
            Some(i) => out[i] = line,
            None => out.insert(name_line + 1, line),
        }
        return Some(joined(&out));
    }
    None
}

/// `text` without the line of `section.key`, where it is written on one line.
pub fn unset(text: &str, section: &str, key: &str) -> String {
    let Some(span) = value_span(text, section, key) else { return text.to_string() };
    let start = text[..span.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[span.end..].find('\n').map_or(text.len(), |at| span.end + at + 1);
    format!("{}{}", &text[..start], &text[end..])
}

/// `text` with one more entry in the list `section.key` (`item` is TOML), unless it is there already.
/// A list over several lines gets a line of its own; comments in it stay.
pub fn append(text: &str, section: &str, key: &str, item: &str) -> String {
    let Some(span) = value_span(text, section, key) else { return set(text, section, key, &format!("[{item}]")) };
    let list = &text[span.clone()];
    let Some(close) = list.rfind(']') else { return text.to_string() };
    if toml::from_str::<toml::Table>(&format!("x = {list}"))
        .ok()
        .and_then(|t| t.get("x").and_then(toml::Value::as_array).cloned())
        .is_some_and(|items| items.iter().any(|have| have.to_string() == item))
    {
        return text.to_string();
    }
    let inside = &list[..close];
    let added = if inside.contains('\n') {
        // the last entry may lack its comma
        let body = inside.trim_end();
        let comma =
            if body.ends_with(',') || body.ends_with('[') || body.lines().last().is_some_and(|l| l.contains('#')) {
                ""
            } else {
                ","
            };
        format!("{body}{comma}\n  {item},\n]")
    } else if inside.trim_start_matches('[').trim().is_empty() {
        format!("[{item}]")
    } else {
        format!("{}, {item}]", inside.trim_end().trim_end_matches(','))
    };
    format!("{}{added}{}", &text[..span.start], &text[span.end..])
}

/// `text` without the entry `item` (TOML) of the list `section.key`; the rest of the list, its
/// comments among it, stays as it is.
pub fn remove(text: &str, section: &str, key: &str, item: &str) -> String {
    let Some(span) = value_span(text, section, key) else { return text.to_string() };
    let list = &text[span.clone()];
    let Some(at) = list.find(item) else { return text.to_string() };
    let line_start = list[..at].rfind('\n').map_or(0, |n| n + 1);
    let line_end = list[at..].find('\n').map_or(list.len(), |n| at + n);
    let line = list[line_start..line_end].trim();
    let (start, end) = if line == item || line == format!("{item},") {
        // alone on its line: the line goes
        (line_start, (line_end + 1).min(list.len()))
    } else {
        let after = &list[at + item.len()..];
        let comma = after.len() - after.trim_start_matches([' ', '\t']).len();
        if after[comma..].starts_with(',') {
            // the entry, its comma and the blank after it
            let rest = &after[comma + 1..];
            let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            (at, at + item.len() + comma + 1 + blank)
        } else {
            // the last one: the comma before it goes with it
            let before = list[..at].trim_end_matches([' ', '\t']);
            match before.strip_suffix(',') {
                Some(kept) => (kept.len(), at + item.len()),
                None => (at, at + item.len()),
            }
        }
    };
    let changed = format!("{}{}", &list[..start], &list[end..]);
    format!("{}{changed}{}", &text[..span.start], &text[span.end..])
}

/// `text` with the section that `moi init` wrote as a proposal (`# [section]` and the `# ` lines under
/// it) switched on. `None` where there is no such proposal.
pub fn uncomment(text: &str, section: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let live =
        |l: &str| l.trim_start().strip_prefix('#').map(|rest| rest.strip_prefix(' ').unwrap_or(rest).to_string());
    let header = lines.iter().position(|l| live(l).is_some_and(|l| bare(&l) == format!("[{section}]")))?;
    let mut out: Vec<String> = lines.iter().map(ToString::to_string).collect();
    for (i, line) in lines.iter().enumerate().skip(header) {
        match live(line) {
            Some(uncommented) => out[i] = uncommented,
            None => break,
        }
    }
    Some(joined(&out))
}

/// Write a changed `moi.toml`, and put the old one back if moi would not accept the new one.
pub fn write(host: &dyn Host, paths: &Paths, before: &str, after: &str) -> Result<(), Error> {
    if before == after {
        return Ok(());
    }
    let path: &Path = &paths.config;
    let mode = host.metadata(path).map_or(0o644, |m| m.mode & 0o777);
    let put = |text: &str| {
        host.write(path, text.as_bytes(), mode).map_err(|e| Error::host(format!("cannot write {}", path.display()), e))
    };
    put(after)?;
    if let Err(e) = crate::config::load(host, paths) {
        put(before)?;
        return Err(Error::Usage(format!(
            "{} was left as it was, because with this change it would not load ({e}); nothing else changed. `moi config check` says what the file holds now",
            path.display()
        )));
    }
    Ok(())
}

/// Change `moi.toml` with `change` and keep the result.
pub fn apply(host: &dyn Host, paths: &Paths, change: impl FnOnce(&str) -> String) -> Result<(), Error> {
    let before = host
        .read_to_string(&paths.config)
        .map_err(|e| Error::host(format!("cannot read {}", paths.config.display()), e))?;
    write(host, paths, &before, &change(&before))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# top\n[server]\nname = \"a\"   # the name\n\n[network]\n# shared = \"x\"\nconnect = [\n  \"one\", # first\n  \"two\"\n]\n\n# [backup]\n# local_dir = \"/b\"\n# paths = [\n#   \"/opt\",\n# ]\n";

    #[test]
    fn an_entry_is_taken_out_of_a_list_and_the_rest_stays() {
        let out = remove(TEXT, "network", "connect", "\"one\"");
        // a comment after the entry stays: it is the owner's
        assert!(out.contains("connect = [\n  # first\n  \"two\"\n]"), "{out}");
        let out = remove(TEXT, "network", "connect", "\"two\"");
        assert!(out.contains("connect = [\n  \"one\", # first\n]"), "{out}");
        let inline = "[restore]\netc_paths = [\"/etc/a\", \"/etc/b\", \"/etc/c\"]\n";
        assert_eq!(
            remove(inline, "restore", "etc_paths", "\"/etc/b\""),
            "[restore]\netc_paths = [\"/etc/a\", \"/etc/c\"]\n"
        );
        assert_eq!(
            remove(inline, "restore", "etc_paths", "\"/etc/c\""),
            "[restore]\netc_paths = [\"/etc/a\", \"/etc/b\"]\n"
        );
        assert_eq!(remove(inline, "restore", "etc_paths", "\"/etc/x\""), inline);
    }

    #[test]
    fn a_written_value_is_replaced_where_it_stands() {
        let out = set(TEXT, "server", "name", "\"b\"");
        assert!(out.contains("name = \"b\"   # the name\n"), "{out}");
        assert_eq!(out.len(), TEXT.len());
    }

    #[test]
    fn a_commented_line_becomes_the_live_one_and_a_new_key_goes_after_the_sections_last() {
        let out = set(TEXT, "network", "shared", "\"proxy\"");
        assert!(out.contains("[network]\nshared = \"proxy\"\nconnect = ["), "{out}");
        let out = set(TEXT, "server", "timezone", "\"Etc/UTC\"");
        assert!(out.contains("[server]\nname = \"a\"   # the name\ntimezone = \"Etc/UTC\"\n\n[network]"), "{out}");
        // after a list over several lines, not inside it
        let out = set(TEXT, "network", "mtu", "1400");
        assert!(out.contains("  \"two\"\n]\nmtu = 1400\n\n# [backup]"), "{out}");
    }

    #[test]
    fn a_section_that_is_not_there_is_added_at_the_end() {
        let out = set(TEXT, "clean", "weekly", "true");
        assert!(out.starts_with(TEXT) && out.ends_with("\n[clean]\nweekly = true\n"), "{out}");
    }

    #[test]
    fn a_list_gets_one_more_entry_once_and_keeps_its_comments() {
        let out = append(TEXT, "network", "connect", "\"three\"");
        assert!(out.contains("  \"one\", # first\n  \"two\",\n  \"three\",\n]"), "{out}");
        assert_eq!(append(&out, "network", "connect", "\"three\""), out);
        assert!(append("[a]\nb = [\"x\"]\n", "a", "b", "\"y\"").contains("b = [\"x\", \"y\"]"));
        assert!(append("[a]\n", "a", "b", "\"y\"").contains("b = [\"y\"]"));
    }

    #[test]
    fn a_proposed_section_is_switched_on() {
        let out = uncomment(TEXT, "backup").unwrap_or_default();
        assert!(out.ends_with("[backup]\nlocal_dir = \"/b\"\npaths = [\n  \"/opt\",\n]\n"), "{out}");
        assert!(uncomment(TEXT, "server").is_none());
    }
}
