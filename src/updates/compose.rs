//! The two things moi changes in a compose file of the user's, each after a yes: the image of a
//! service, and a service taken out. Everything else stays byte for byte, and what comes out is read
//! back and held to exactly that change before it is written (ARCHITECTURE.md § Updates (The compose
//! file)).

use std::ops::Range;

use serde_json::Value;

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A line that says nothing: empty, or a comment.
fn silent(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#')
}

fn key(line: &str) -> &str {
    let line = line.trim();
    line.split(':').next().unwrap_or_default().trim().trim_matches(['"', '\''])
}

/// The lines of a service, its own name's first, without the comments that lead the next one.
fn block(lines: &[&str], service: &str) -> Option<Range<usize>> {
    let top = lines.iter().position(|l| indent(l) == 0 && !silent(l) && key(l) == "services")?;
    let inside = |l: &&str| silent(l) || indent(l) > 0;
    let end = top + 1 + lines[top + 1..].iter().take_while(|l| inside(l)).count();
    let level = lines[top + 1..end].iter().find(|l| !silent(l)).map(|l| indent(l))?;
    let start =
        (top + 1..end).find(|n| !silent(lines[*n]) && indent(lines[*n]) == level && key(lines[*n]) == service)?;
    let mut stop = (start + 1..end).find(|n| !silent(lines[*n]) && indent(lines[*n]) <= level).unwrap_or(end);
    while stop > start + 1 && silent(lines[stop - 1]) {
        stop -= 1;
    }
    Some(start..stop)
}

fn services(text: &str) -> Value {
    crate::yaml::parse(text)["services"].clone()
}

/// The file with the image of `service` set to `to`, where it is written as `from`.
///
/// # Errors
/// Why moi does not change it: the service or its image is not written there plainly.
pub fn with_image(text: &str, service: &str, from: &str, to: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let range = block(&lines, service).ok_or_else(|| format!("it has no service {service} that moi can read"))?;
    let level = lines[range.clone()].iter().skip(1).find(|l| !silent(l)).map_or(0, |l| indent(l));
    let at = range
        .clone()
        .skip(1)
        .find(|n| indent(lines[*n]) == level && !silent(lines[*n]) && key(lines[*n]) == "image")
        .ok_or_else(|| format!("the service {service} names no image in it"))?;
    if !lines[at].contains(from) {
        return Err(format!(
            "the image of {service} is not written there as {from} but as `{}`: change that line by hand",
            lines[at].trim()
        ));
    }
    let line = lines[at].replacen(from, to, 1);
    let mut out: Vec<&str> = lines.clone();
    out[at] = &line;
    let out = out.concat();
    let mut wanted = services(text);
    wanted[service]["image"] = Value::String(to.to_string());
    if services(&out) == wanted {
        Ok(out)
    } else {
        Err(format!("moi cannot change the image of {service} there and nothing else: change it by hand"))
    }
}

/// The file without `service`.
///
/// # Errors
/// Why moi does not take it out: it is the only one, or not written there plainly.
pub fn without(text: &str, service: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let range = block(&lines, service).ok_or_else(|| format!("it has no service {service} that moi can read"))?;
    let mut wanted = services(text);
    let Some(all) = wanted.as_object_mut().filter(|all| all.len() > 1) else {
        return Err(format!("{service} is its only service"));
    };
    all.remove(service);
    let mut out: Vec<&str> = lines[..range.start].to_vec();
    // one empty line between two services, not two
    let rest = &lines[range.end..];
    let gap = out.last().is_some_and(|l| l.trim().is_empty()) && rest.first().is_some_and(|l| l.trim().is_empty());
    out.extend(rest.iter().skip(usize::from(gap)));
    let out = out.concat();
    if services(&out) == wanted {
        Ok(out)
    } else {
        Err(format!("moi cannot take {service} out of it and leave the rest as it is"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const FILE: &str = "# my stack\nservices:\n  # films\n  jellyfin:\n    image: \"jellyfin/jellyfin:10.10.7\"   # pinned\n    environment:\n      image: not-this\n\n  # keeps them new\n  watchtower:\n    image: containrrr/watchtower\n    restart: always\n\n  # music\n  navidrome:\n    image: deluan/navidrome:0.53.3\n\nnetworks:\n  web:\n    external: true\n";

    #[test]
    fn an_image_is_changed_in_its_line_and_nowhere_else() {
        let out = with_image(FILE, "jellyfin", "jellyfin/jellyfin:10.10.7", "jellyfin/jellyfin:10.11.0").unwrap();
        assert_eq!(out, FILE.replace("10.10.7", "10.11.0"));
        // written with a variable: the user's own line, and said so
        let text = FILE.replace("0.53.3", "${TAG:-0.53.3}");
        let why = with_image(&text, "navidrome", "deluan/navidrome:0.53.3", "deluan/navidrome:0.54.0").unwrap_err();
        assert!(why.contains("change that line by hand"), "{why}");
        assert!(with_image(FILE, "nobody", "a:1", "a:2").is_err());
    }

    #[test]
    fn a_service_goes_with_its_lines_and_leaves_the_others_their_comments() {
        let out = without(FILE, "watchtower").unwrap();
        assert!(!out.contains("containrrr") && out.contains("  # music\n  navidrome:\n"), "{out}");
        assert!(out.contains("      image: not-this\n\n"), "{out}");
        assert!(without("services:\n  watchtower:\n    image: w\n", "watchtower").is_err());
    }
}
