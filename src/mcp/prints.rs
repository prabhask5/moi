//! The prints of moi's pages: which everyday object a page shows for a change, a command or a grant, in
//! which inks, and the elements the page's script (`assets/prints.js`) prints them in.
//!
//! Spec: ARCHITECTURE.md § The connector (The look). Each object means one thing everywhere, and a
//! series always counts something: one print for each change, grant, passkey, digit or call. The
//! pictures themselves are `assets/prints.bin`, drawn from their shapes by `tests/suite/prints.rs`.

use std::fmt::Write as _;

/// An everyday object, and the one thing it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// Something needs the user.
    Phone,
    /// A passkey.
    Key,
    /// The moi PIN.
    Lock,
    /// `write`, and a write window.
    Pencil,
    /// `exec`: root.
    Match,
    /// `read`: looking.
    Loupe,
    /// Cleaning up.
    Scissors,
    /// A secret.
    Envelope,
    /// The connection to moi.
    Plug,
    /// Uptime Kuma.
    Bell,
    /// The server.
    Computer,
    /// A DNS record.
    Sign,
    /// A tunnel rule.
    Tunnel,
    /// The name of an app.
    Tag,
    /// Who may come in.
    Door,
    /// The firewall.
    Bricks,
    /// A container.
    Box,
    /// `plan`: nothing made yet.
    Bulb,
    /// Backups, and what is kept.
    Safe,
    /// A new grant.
    Ticket,
}

impl Picture {
    /// Every picture, in the order of `assets/prints.bin`.
    pub const ALL: [Self; 20] = [
        Self::Phone,
        Self::Key,
        Self::Lock,
        Self::Pencil,
        Self::Match,
        Self::Loupe,
        Self::Scissors,
        Self::Envelope,
        Self::Plug,
        Self::Bell,
        Self::Computer,
        Self::Sign,
        Self::Tunnel,
        Self::Tag,
        Self::Door,
        Self::Bricks,
        Self::Box,
        Self::Bulb,
        Self::Safe,
        Self::Ticket,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Key => "key",
            Self::Lock => "lock",
            Self::Pencil => "pencil",
            Self::Match => "match",
            Self::Loupe => "loupe",
            Self::Scissors => "scissors",
            Self::Envelope => "envelope",
            Self::Plug => "plug",
            Self::Bell => "bell",
            Self::Computer => "computer",
            Self::Sign => "sign",
            Self::Tunnel => "tunnel",
            Self::Tag => "tag",
            Self::Door => "door",
            Self::Bricks => "bricks",
            Self::Box => "box",
            Self::Bulb => "bulb",
            Self::Safe => "safe",
            Self::Ticket => "ticket",
        }
    }

    /// The picture of a change, from what `moi log` calls it.
    #[must_use]
    pub fn of_change(what: &str) -> Self {
        let what = what.to_lowercase();
        CHANGES.iter().find(|(words, _)| words.iter().any(|w| what.contains(w))).map_or(Self::Computer, |(_, p)| *p)
    }

    /// The picture of a command of moi's that changes something, from its first word.
    #[must_use]
    pub fn of_command(line: &str) -> Self {
        let first = line.split_whitespace().next().unwrap_or_default();
        COMMANDS.iter().find(|(words, _)| words.contains(&first)).map_or(Self::Computer, |(_, p)| *p)
    }
}

/// The pictures of what may change, by a word of its name; the first row with one decides, so what is
/// particular comes before what is general.
const CHANGES: &[(&[&str], Picture)] = &[
    (&["sign-in", "access application", "access policy", "sshd", "login"], Picture::Door),
    (&["dns"], Picture::Sign),
    (&["tunnel", "worker"], Picture::Tunnel),
    (&["monitor", "kuma", "notification", "status page"], Picture::Bell),
    (&["backup", "bundle", "archive", "restore", "snapshot"], Picture::Safe),
    (&["firewall", "port ", "ports"], Picture::Bricks),
    (&["secret", "token", "password"], Picture::Envelope),
    (&["container", "docker", "image", "stack", "volume"], Picture::Box),
    (&["route", "public name", "name ", "card", "certificate"], Picture::Tag),
    (&["key"], Picture::Key),
];

/// The pictures of the commands, by their first word.
const COMMANDS: &[(&[&str], Picture)] = &[
    (&["route", "certificate"], Picture::Tag),
    (&["monitors"], Picture::Bell),
    (&["backup", "push", "pull", "restore", "data", "keep", "snapshot", "context", "archive", "undo"], Picture::Safe),
    (&["firewall"], Picture::Bricks),
    (&["updates", "boot"], Picture::Box),
    (&["clean"], Picture::Scissors),
    (&["secret"], Picture::Envelope),
    (&["ssh"], Picture::Door),
    (&["cloudflare"], Picture::Tunnel),
];

/// Both tables for the widget in the chat, which picks its pictures itself: `[[words, picture], …]`.
#[must_use]
pub fn tables() -> serde_json::Value {
    let plain =
        |rows: &[(&[&str], Picture)]| rows.iter().map(|(w, p)| serde_json::json!([w, p.name()])).collect::<Vec<_>>();
    serde_json::json!({ "changes": plain(CHANGES), "commands": plain(COMMANDS) })
}

/// The inks a finished print takes in a series, by its place in it.
const FULL: [&str; 7] = ["a", "e", "c", "b", "d", "h", "f"];
/// The same places before anything is made: white on its ground.
const PROOF: [&str; 3] = ["pa", "pb", "pc"];

/// The inks of the `i`th finished print of a series.
#[must_use]
pub fn full(i: usize) -> &'static str {
    FULL[i % FULL.len()]
}

/// The inks of the `i`th print of a series of which nothing is made yet.
#[must_use]
pub fn proof(i: usize) -> &'static str {
    PROOF[i % PROOF.len()]
}

/// Only its dots: no colour.
pub const GHOST: &str = "ghost";

/// One print.
#[derive(Debug, Clone)]
pub struct Print {
    pub picture: Picture,
    /// The set of inks, as `assets/prints.js` names them.
    pub inks: &'static str,
    /// What tells it from the others of its series when the page is read again; letters and digits.
    pub key: String,
    /// How much of its dots has gone, in hundredths.
    pub thin: u8,
}

impl Print {
    #[must_use]
    pub fn new(picture: Picture, inks: &'static str) -> Self {
        Self { picture, inks, key: String::new(), thin: 0 }
    }

    #[must_use]
    pub fn key(mut self, key: &str) -> Self {
        self.key = key.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        self
    }

    #[must_use]
    pub fn thin(mut self, thin: u8) -> Self {
        self.thin = thin;
        self
    }

    /// The canvas the page's script prints it on.
    #[must_use]
    pub fn html(&self, class: &str) -> String {
        let key = if self.key.is_empty() { String::new() } else { format!(r#" data-pk="{}""#, self.key) };
        let thin = if self.thin == 0 { String::new() } else { format!(r#" data-thin="{}""#, self.thin) };
        format!(
            r#"<canvas class="{class}" data-n="{}" data-v="{}"{key}{thin}></canvas>"#,
            self.picture.name(),
            self.inks
        )
    }
}

/// The most prints a series shows; the page's list has them all.
pub const MOST: usize = 12;

/// Prints edge to edge: up to four of them in a row, more in two, and on a computer up to six in one.
/// How tall they stand is the stylesheet's, by the page they are on.
#[must_use]
pub fn series(prints: &[Print]) -> String {
    let shown = &prints[..prints.len().min(MOST)];
    let mut out = format!(r#"<div class="series n{}" data-k="prints" aria-hidden="true">"#, shown.len());
    for p in shown {
        out.push_str(&p.html("pr"));
    }
    out.push_str("</div>");
    out
}

/// The small print at the start of a row.
#[must_use]
pub fn small(picture: Picture, inks: &'static str) -> String {
    Print::new(picture, inks).html("pr s").replace("<canvas ", r#"<canvas aria-hidden="true" "#)
}

/// The inks of a small print in a list of calls: the same for the same call each time it is read.
#[must_use]
pub fn of_moment(picture: Picture, at: i64) -> &'static str {
    const SOME: [&str; 7] = ["a", "c", "h", "d", "e", "b", "f"];
    if picture == Picture::Match {
        return "g";
    }
    SOME[usize::try_from(at.rem_euclid(7)).unwrap_or(0)]
}

/// Time left as a line of dots: the ones left, the one going now, the specks of those gone. `left` is
/// what is left of the whole, 0 to 1; `says` how long that is, `then` what happens at its end.
#[must_use]
pub fn drain(left: f64, says: &str, then: &str) -> String {
    let mut out = format!(
        r#"<div class="drain" data-k="time"><div class="ft"><span data-num>{says}</span><span>{then}</span></div>"#
    );
    // more dots where there is more room: a phone's line, a computer's
    for (dots, class) in [(40_u8, "m-only"), (64, "d-only")] {
        let _ = write!(out, r#"<svg class="{class}" viewBox="0 0 {} 9" aria-hidden="true">"#, u16::from(dots) * 9);
        let whole = left.clamp(0.0, 1.0) * f64::from(dots);
        for i in 0..dots {
            let of_it = (whole - f64::from(i)).clamp(0.0, 1.0);
            let going = if of_it > 0.0 && whole - f64::from(i) <= 1.0 { r#" class="lit""# } else { "" };
            let (x, r) = (f64::from(i) * 9.0 + 4.5, 0.9 + 3.1 * of_it);
            let _ = write!(out, r#"<circle cx="{x}" cy="4.5" r="{r:.2}"{going}/>"#);
        }
        out.push_str("</svg>");
    }
    out.push_str("</div>");
    out
}
