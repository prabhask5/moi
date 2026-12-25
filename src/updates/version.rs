//! What an image's tag or version label says of its release: whether one is newer than another, and
//! how far the step is (ARCHITECTURE.md § Updates (How far a step is)).

use std::cmp::Ordering;

/// A release as a tag names it: `v3.8.3`, `2.5.13`, `15.8-alpine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `v` or nothing.
    prefix: String,
    parts: Vec<u64>,
    /// What follows the numbers: `-alpine`, `-ls#`, `-sha-#`, or nothing. What names one build (a
    /// commit, a count of builds) is a `#`: it is another in each release of the same kind.
    suffix: String,
    /// That count, where there is one.
    build: u64,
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
        let (suffix, build) = kind(suffix);
        Some(Self { prefix: prefix.to_string(), parts: parts?, suffix, build })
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
        self.order(than) == Ordering::Greater
    }

    fn order(&self, other: &Self) -> Ordering {
        self.parts.cmp(&other.parts).then(self.build.cmp(&other.build))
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

/// What follows a release's numbers, with a `#` for what names one build, and the count of builds.
/// Only what is known to be that: `-ls257` and `-r5` count the builds of one release, and a word of
/// seven or more hexadecimal digits with both kinds of digit is a commit. `-pg16` or `-alpine3.21`
/// name what the image is made of, and another of them is another flavour.
fn kind(suffix: &str) -> (String, u64) {
    let mut build = 0;
    let named = |word: &str| -> Option<(&'static str, u64)> {
        ["ls", "r"].into_iter().find_map(|counted| Some((counted, word.strip_prefix(counted)?.parse().ok()?)))
    };
    let commit = |word: &str| {
        let hex = word.strip_prefix('g').unwrap_or(word);
        (7..=40).contains(&hex.len())
            && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && hex.bytes().any(|b| b.is_ascii_digit())
            && (hex.bytes().any(|b| b.is_ascii_lowercase()) || suffix.contains("sha-"))
    };
    let mut kind = String::new();
    for piece in suffix.split_inclusive(['-', '+', '_', '.']) {
        let word = piece.trim_end_matches(['-', '+', '_', '.']);
        if let Some((counted, n)) = named(word) {
            build = n;
            kind.push_str(counted);
            kind.push('#');
        } else if commit(word) {
            kind.push('#');
        } else {
            kind.push_str(word);
        }
        kind.push_str(&piece[word.len()..]);
    }
    (kind, build)
}

/// The newest release among `tags` that is newer than the tag `now`, of the same kind. `near`: only
/// one that is no [`Step::Major`] away.
pub fn newest<'a>(now: &str, tags: impl IntoIterator<Item = &'a str>, near: bool) -> Option<String> {
    let now = Version::parse(now).filter(Version::pins)?;
    tags.into_iter()
        .filter_map(|tag| Some((Version::parse(tag)?, tag)))
        .filter(|(version, _)| version.like(&now) && version.newer_than(&now))
        .filter(|(version, _)| !near || now.step(version) == Step::Small)
        .max_by(|(a, _), (b, _)| a.order(b))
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
    fn a_tag_with_a_commit_or_a_count_of_builds_has_newer_ones_and_another_flavour_is_none() {
        let days = [
            "latest",
            "2026.08.10-sha-5d1f0aa",
            "2026.12.21-sha-1234567",
            "2026.12.21-sha-1234567_arm64",
            "2026.12.14-sha-342e6e2",
        ];
        assert_eq!(newest("2026.08.03-sha-022b374", days, false).as_deref(), Some("2026.12.21-sha-1234567"));
        assert_eq!(newest("5.2.0-ls288", ["5.2.0-ls289", "5.2.0-ls99"], true).as_deref(), Some("5.2.0-ls289"));
        assert_eq!(newest("5.2.0-ls289", ["5.2.0-ls288", "5.2.0"], true), None);
        assert_eq!(
            newest("16.2.0-debian-12-r5", ["16.3.0-debian-12-r0"], true).as_deref(),
            Some("16.3.0-debian-12-r0")
        );
        let flavours = ["2.18.0-pg17", "2.18.0-alpine", "2.18.0-pg16-rc1"];
        assert_eq!(newest("2.17.2-pg16", flavours, true), None);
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
