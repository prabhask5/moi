//! What an image's tag or version label says of its release: whether one is newer than another, and
//! how far the step is (ARCHITECTURE.md § Updates (How far a step is)).

use std::cmp::Ordering;

/// A release as a tag names it: `v3.8.3`, `2.5.13`, `15.8-alpine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `v` or nothing.
    prefix: String,
    parts: Vec<u64>,
    /// What follows the numbers: `-alpine`, `-ls257`, or nothing.
    suffix: String,
}

/// How far it is from one release to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Another major version, or for a 0.x app another minor one: its authors may break things here.
    Major,
    /// Anything less.
    Small,
}

impl Version {
    /// `None` for a tag that names no release (`latest`, `stable`, a commit).
    pub fn parse(text: &str) -> Option<Self> {
        let (prefix, rest) = match text.strip_prefix('v') {
            Some(rest) => ("v", rest),
            None => ("", text),
        };
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
        let (numbers, suffix) = rest.split_at(end);
        let numbers = numbers.trim_end_matches('.');
        let parts: Option<Vec<u64>> = numbers.split('.').map(|n| n.parse().ok()).collect();
        let plain = suffix.is_empty() || suffix.starts_with(['-', '+', '_']);
        plain.then_some(())?;
        Some(Self { prefix: prefix.to_string(), parts: parts?, suffix: suffix.to_string() })
    }

    /// Whether a tag pins a release: `2.5.13` and `15.8` do; `2` follows a whole major version, and
    /// so moves by itself.
    pub fn pins(&self) -> bool {
        self.parts.len() > 1
    }

    /// The step from `self` to `to`.
    pub fn step(&self, to: &Self) -> Step {
        let part = |version: &Self, n: usize| version.parts.get(n).copied().unwrap_or(0);
        let other = |n: usize| part(self, n) != part(to, n);
        if other(0) || (part(self, 0) == 0 && other(1)) { Step::Major } else { Step::Small }
    }

    fn newer_than(&self, than: &Self) -> bool {
        self.parts.cmp(&than.parts) == Ordering::Greater
    }

    /// The same way of naming releases: the prefix, how many numbers, and what follows them. A
    /// release candidate, another flavour of the image and a rolling tag are none of it, and neither
    /// is a scheme the app has left (years after small numbers).
    fn like(&self, other: &Self) -> bool {
        let years = |version: &Self| version.parts[0] >= 1000;
        self.prefix == other.prefix
            && self.parts.len() == other.parts.len()
            && self.suffix == other.suffix
            && years(self) == years(other)
    }
}

/// The newest release among `tags` that is newer than the tag `now`, of the same kind. `near`: only
/// one that is no [`Step::Major`] away.
pub fn newest<'a>(now: &str, tags: impl IntoIterator<Item = &'a str>, near: bool) -> Option<String> {
    let now = Version::parse(now).filter(Version::pins)?;
    tags.into_iter()
        .filter_map(|tag| Some((Version::parse(tag)?, tag)))
        .filter(|(version, _)| version.like(&now) && version.newer_than(&now))
        .filter(|(version, _)| !near || now.step(version) == Step::Small)
        .max_by(|(a, _), (b, _)| a.parts.cmp(&b.parts))
        .map(|(_, tag)| tag.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_that_names_no_release_pins_nothing() {
        for tag in ["latest", "stable", "main", "sha-1f3c", "", "v", "3d1", "2.x"] {
            assert_eq!(Version::parse(tag), None, "{tag}");
        }
        assert!(!Version::parse("16").unwrap().pins() && !Version::parse("v3").unwrap().pins());
        assert!(Version::parse("15.8").unwrap().pins() && Version::parse("v3.8.3").unwrap().pins());
    }

    #[test]
    fn the_newest_release_is_of_the_same_kind_and_near_when_asked() {
        let tags = [
            "latest",
            "2",
            "2.5",
            "2.5.13",
            "2.5.14",
            "2.6.0-rc.1",
            "2.6.0",
            "2.6.0-slim",
            "3.0.1",
            "v9.0.0",
            "20240101.1.1",
        ];
        assert_eq!(newest("2.5.13", tags, true).as_deref(), Some("2.6.0"));
        assert_eq!(newest("2.5.13", tags, false).as_deref(), Some("3.0.1"));
        assert_eq!(newest("3.0.1", tags, false), None);
        assert_eq!(newest("2", tags, false), None);
        assert_eq!(newest("2.5.0-slim", tags, true).as_deref(), Some("2.6.0-slim"));
        // ten is more than nine
        assert_eq!(newest("1.9.0", ["1.10.0", "1.9.9"], true).as_deref(), Some("1.10.0"));
    }

    #[test]
    fn for_an_app_before_its_first_major_a_minor_step_is_the_large_one() {
        assert_eq!(newest("0.18.1", ["0.18.2", "0.19.0"], true).as_deref(), Some("0.18.2"));
        let step = |a: &str, b: &str| Version::parse(a).unwrap().step(&Version::parse(b).unwrap());
        assert_eq!(step("0.18.1", "0.19.0"), Step::Major);
        assert_eq!(step("0.18.1", "0.18.2"), Step::Small);
        assert_eq!(step("4.0.9.2244-ls250", "4.0.10.2544-ls257"), Step::Small); // words-ok: another app's versions
        assert_eq!(step("16", "17"), Step::Major);
    }
}
