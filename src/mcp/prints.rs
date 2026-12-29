//! Which everyday object stands for a change, a command or a grant, in the app and in the chat.
//!
//! Spec: ARCHITECTURE.md § The connector (The look). Each object means one thing everywhere. The
//! pictures themselves are drawn from their shapes by `tests/suite/prints.rs`.

/// An everyday object, and the one thing it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// Something needs the user.
    Phone,
    /// A passkey.
    Key,
    /// The passcode.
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

/// The inks of a small print in a list of calls: the same for the same call each time it is read.
#[must_use]
pub fn of_moment(picture: Picture, at: i64) -> &'static str {
    const SOME: [&str; 7] = ["a", "c", "h", "d", "e", "b", "f"];
    if picture == Picture::Match {
        return "g";
    }
    SOME[usize::try_from(at.rem_euclid(7)).unwrap_or(0)]
}
