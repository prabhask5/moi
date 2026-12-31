//! The lasting session of Terminal (ARCHITECTURE.md § The app, Terminal): the conversation with tmux
//! that keeps it.
//!
//! tmux keeps the session; it does not draw it. moi is a client in tmux's control mode (tmux(1),
//! CONTROL MODE): what the session prints reaches the page byte for byte, and what is typed reaches the
//! session the same way, so scrolling, copying, the mouse and the colours are the page's own, as without
//! tmux. Only on coming back does moi draw: the lines above the screen, the screen, and the modes the
//! program in it had set.

use std::time::Duration;

use crate::host::Cmd;

/// tmux's server of its own, apart from any the user runs.
const SOCKET: &str = "moi";
const NAME: &str = "moi";
/// The lines above the screen that are kept, and drawn again on coming back.
const HISTORY: u32 = 5000;

/// tmux's server of the session, asked one thing.
fn asked(args: &[&str]) -> Cmd {
    Cmd::new("env")
        .args(["-u", "TMUX", "-u", "TMUX_PANE", "-u", "TMUX_TMPDIR", "tmux", "-L", SOCKET])
        .args(args.iter().copied())
}

/// Whether there is a session.
pub fn there() -> Cmd {
    asked(&["has-session", "-t", &format!("={NAME}")])
}

/// The clients of the session, each with its process and whether it is in control mode.
pub fn clients() -> Cmd {
    asked(&["list-clients", "-F", "#{client_pid} #{client_control_mode}"]).timeout(Duration::from_secs(5))
}

/// The processes of those in control mode, as [`clients`] is answered.
pub fn in_control_mode(answer: &str) -> Vec<u32> {
    answer.lines().filter_map(|line| line.strip_suffix(" 1")?.parse().ok()).collect()
}

/// tmux as moi starts it: a client in control mode, which makes the session where there is none and
/// comes to the one there is, beside the other devices that show it.
pub fn tmux(size: (u16, u16), home: &str, language: &str) -> Cmd {
    let (columns, rows) = (size.0.to_string(), size.1.to_string());
    let history = HISTORY.to_string();
    // the shell in it is as in a plain terminal: it knows of no tmux, so one can be started there
    let shell = "exec env -u TMUX -u TMUX_PANE -u TERM_PROGRAM -u TERM_PROGRAM_VERSION \"$SHELL\" -l";
    let mut args: Vec<&str> = vec!["-u", "-L", SOCKET, "-f", "/dev/null", "-C", "start-server"];
    for (name, value) in [("COLORTERM", "truecolor"), ("LANG", language)] {
        args.extend([";", "set-environment", "-g", name, value]);
    }
    for (option, value) in [
        ("history-limit", history.as_str()),
        ("default-terminal", "xterm-256color"),
        ("default-command", shell),
        ("status", "off"),
        ("remain-on-exit", "off"),
        ("allow-passthrough", "off"),
    ] {
        args.extend([";", "set-option", "-gq", option, value]);
    }
    args.extend([";", "new-session", "-A", "-s", NAME, "-c", home, "-x", &columns, "-y", &rows]);
    Cmd::new("env").args(["-u", "TMUX", "-u", "TMUX_PANE", "-u", "TMUX_TMPDIR", "tmux"]).args(args)
}

/// The first word of the answer that holds the session's state.
const STATE: &str = "moi-state";
const FIELDS: [&str; 19] = [
    "pane_id",
    "history_size",
    "cursor_x",
    "cursor_y",
    "alternate_on",
    "alternate_saved_x",
    "alternate_saved_y",
    "cursor_flag",
    "keypad_cursor_flag",
    "keypad_flag",
    "wrap_flag",
    "origin_flag",
    "mouse_standard_flag",
    "mouse_button_flag",
    "mouse_all_flag",
    "mouse_sgr_flag",
    "scroll_region_upper",
    "scroll_region_lower",
    PASTE,
];
/// Whether the program marks what is pasted (`ESC [ ? 2004 h`), which is how a shell keeps from running
/// pasted lines one by one. tmux tells it to nobody, so moi keeps it with the pane.
const PASTE: &str = "@moi_paste";

/// What tmux said about the pane when moi came back to it.
#[derive(Debug, Default)]
struct State(Vec<String>);

impl State {
    fn text(&self, field: &str) -> &str {
        FIELDS.iter().position(|f| *f == field).and_then(|at| self.0.get(at)).map_or("", String::as_str)
    }

    fn number(&self, field: &str) -> u32 {
        self.text(field).parse().unwrap_or(0)
    }

    fn on(&self, field: &str) -> bool {
        self.number(field) > 0
    }
}

/// How many seconds the page may be behind before tmux gives up what waits for it, and the session is
/// drawn again: a page that reads nothing neither fills the memory nor makes Ctrl-C wait.
const BEHIND: u8 = 1;

/// The session gets the size of the device that uses it, and keeps it until it is given another
/// (tmux(1), resize-window: the window's `window-size` becomes `manual`. Set for all windows beforehand
/// it makes tmux 3.4 end when it starts).
fn resize(size: (u16, u16)) -> String {
    format!("resize-window -t ={NAME}: -x {} -y {}\n", size.0, size.1)
}

/// What is asked to draw the session: its state, and the three pictures. `turn` comes back with the
/// state, so that the answers to an earlier asking are told from these.
fn whole(turn: u32) -> String {
    let fields: Vec<String> = FIELDS.iter().map(|field| format!("#{{{field}}}")).collect();
    let target = format!("-t ={NAME}:");
    format!(
        "display-message -p {target} '{STATE} {turn} {}'\ncapture-pane -p -e -J {target} -S - -E -1\ncapture-pane -p -e -q -a {target}\ncapture-pane -p -e {target}\n",
        fields.join(" ")
    )
}

/// What a line of tmux's amounts to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// For the terminal.
    pub show: Vec<u8>,
    /// For tmux.
    pub tell: String,
    /// tmux is done with this client: the session ended, or another one took it.
    pub over: bool,
}

/// The conversation with tmux, without the pipes: lines in, bytes for the terminal and commands out.
#[derive(Debug, Default)]
pub struct Client {
    /// The page's size.
    size: (u16, u16),
    /// The session's, which another device that uses it changes.
    now: (u16, u16),
    /// The answer being read: its number, and its lines.
    block: Option<(Vec<u8>, Vec<Vec<u8>>)>,
    state: Option<State>,
    /// The pane, once it is known.
    pane: String,
    /// Which asking for the whole session the answer is awaited of.
    turn: u32,
    /// The three pictures after the state: the lines above, the screen under a full-screen program, the
    /// screen.
    pictures: Vec<Vec<Vec<u8>>>,
    drawn: bool,
    /// Something was drawn by its place on the screen, not only passed on.
    placed: bool,
    /// What the page shows goes, and all of it is drawn again: tmux gave up what the page was too slow for,
    /// or it was drawn for another device's size.
    again: bool,
    questions: Questions,
}

impl Client {
    /// The client, and what it asks first.
    pub fn new(size: (u16, u16)) -> (Self, String) {
        let ask = format!("refresh-client -f pause-after={BEHIND}\n{}{}", resize(size), whole(0));
        (Self { size, now: size, ..Self::default() }, ask)
    }

    /// The session is on the terminal.
    pub fn ready(&self) -> bool {
        !self.pane.is_empty() && (self.drawn || self.again)
    }

    /// One line of tmux's, without its end.
    pub fn heard(&mut self, line: &[u8]) -> Heard {
        let mut heard = Heard::default();
        if let Some((number, lines)) = &mut self.block {
            let end = [b"%end ".as_slice(), b"%error "].iter().any(|word| line.strip_prefix(*word) == Some(number));
            if !end {
                lines.push(line.to_vec());
                return heard;
            }
            let lines = self.block.take().map(|(_, lines)| lines).unwrap_or_default();
            heard.show = self.answered(lines);
        } else if let Some(number) = line.strip_prefix(b"%begin ") {
            self.block = Some((number.to_vec(), Vec::new()));
        } else if let Some((pane, text)) = printed(line) {
            // before the picture is drawn, it is in the picture
            if self.drawn && pane == self.pane.as_bytes() {
                heard.show = self.questions.without(&unescaped(text));
                if let Some(paste) = self.questions.paste.take() {
                    heard.tell = format!("set-option -p -t {} {PASTE} {}\n", self.pane, u8::from(paste));
                }
            }
        } else if line.strip_prefix(b"%pause ").is_some_and(|pane| pane == self.pane.as_bytes()) {
            self.again = true;
            let whole = self.anew();
            heard.tell = format!("refresh-client -A '{}:continue'\n{whole}", self.pane);
        } else if let Some(now) = laid_out(line) {
            self.now = now;
        } else if line == b"%exit" || line.starts_with(b"%exit ") {
            heard.over = true;
        }
        heard
    }

    /// Forget what was asked, and ask for the whole session.
    fn anew(&mut self) -> String {
        (self.state, self.drawn) = (None, false);
        self.pictures.clear();
        self.questions = Questions::default();
        self.turn += 1;
        whole(self.turn)
    }

    fn answered(&mut self, lines: Vec<Vec<u8>>) -> Vec<u8> {
        if self.drawn {
            return Vec::new();
        }
        let Some(state) = &self.state else {
            let words = lines.first().map(|line| String::from_utf8_lossy(line).to_string()).unwrap_or_default();
            if let Some(rest) = words.strip_prefix(&format!("{STATE} {} ", self.turn)) {
                let state = State(rest.split(' ').map(str::to_string).collect());
                state.text("pane_id").clone_into(&mut self.pane);
                self.state = Some(state);
            }
            return Vec::new();
        };
        self.pictures.push(lines);
        let [above, under, screen] = self.pictures.as_slice() else { return Vec::new() };
        let mut picture = picture(state, self.size.1, above, under, screen);
        self.placed |= !picture.is_empty();
        if std::mem::take(&mut self.again) {
            picture.splice(..0, [AS_NEW, EMPTY].concat());
        }
        self.drawn = true;
        self.pictures.clear();
        picture
    }

    /// What was typed, as commands for tmux: every byte as it came.
    pub fn typed(&self, bytes: &[u8]) -> String {
        let mut out = String::new();
        for part in bytes.chunks(200) {
            out.push_str("send-keys -t ");
            out.push_str(&self.pane);
            out.push_str(" -H");
            for byte in part {
                out.push_str(&format!(" {byte:02x}"));
            }
            out.push('\n');
        }
        out
    }

    /// The page has this size and is used now. Where another device used the session meanwhile, it gets
    /// this one's size again and is drawn anew: what the page shows was wrapped for the other.
    pub fn used(&mut self, size: (u16, u16)) -> Option<String> {
        let size = if size.0 == 0 || size.1 == 0 { self.size } else { size };
        let (changed, away) = (size != self.size, self.now != self.size);
        if !changed && !away {
            return None;
        }
        (self.size, self.now) = (size, size);
        let mut tell = resize(size);
        // a picture is made for one height, so one that is not drawn yet is asked for again. A page's own
        // change of size moves its lines itself: drawing them again would lose the place of who reads
        if away || !self.drawn {
            self.again |= self.placed || away;
            tell.push_str(&self.anew());
        }
        Some(tell)
    }
}

/// The size of the session after a change of it: `%layout-change @0 b25d,80x24,0,0,1 …`.
fn laid_out(line: &[u8]) -> Option<(u16, u16)> {
    let text = std::str::from_utf8(line.strip_prefix(b"%layout-change ")?).ok()?;
    let (columns, rows) = text.split(',').nth(1)?.split_once('x')?;
    Some((columns.parse().ok()?, rows.parse().ok()?))
}

/// What a pane printed: `%output <pane> <text>`, or `%extended-output <pane> <ms behind> … : <text>` from
/// a tmux that was told to watch how far behind the terminal is.
fn printed(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let word = |text: &[u8], end: &[u8]| text.windows(end.len()).position(|part| part == end);
    if let Some(rest) = line.strip_prefix(b"%output ") {
        let at = word(rest, b" ")?;
        return Some((&rest[..at], &rest[at + 1..]));
    }
    let rest = line.strip_prefix(b"%extended-output ")?;
    let (pane, text) = (word(rest, b" ")?, word(rest, b" : ")?);
    Some((&rest[..pane], &rest[text + 3..]))
}

/// tmux writes a byte below the space, and the backslash, as `\` and three octal digits.
fn unescaped(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while let Some(byte) = text.get(at) {
        let octal = text.get(at + 1..at + 4).filter(|d| *byte == b'\\' && d.iter().all(|c| (b'0'..=b'7').contains(c)));
        if let Some(digits) = octal {
            let value = digits.iter().fold(0_u32, |value, digit| value * 8 + u32::from(digit - b'0'));
            out.push(u8::try_from(value).unwrap_or(b'?'));
            at += 4;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    out
}

/// The session as it was, drawn on a terminal that has shown something else or nothing: the lines above
/// the screen where the page scrolls back to them, the screen, and what the program in it had set.
fn picture(state: &State, rows: u16, above: &[Vec<u8>], under: &[Vec<u8>], screen: &[Vec<u8>]) -> Vec<u8> {
    let blank = |lines: &[Vec<u8>]| lines.iter().all(Vec::is_empty);
    let above = if state.number("history_size") > 0 { above } else { &[] };
    // a session that starts: what the login said stays where it is
    if above.is_empty() && blank(screen) && !state.on("alternate_on") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut put = |bytes: &[u8]| out.extend_from_slice(bytes);
    for line in above {
        put(line);
        put(b"\x1b[0m\r\n");
    }
    // everything so far goes above the screen
    for _ in 1..rows {
        put(b"\r\n");
    }
    let draw = |put: &mut dyn FnMut(&[u8]), lines: &[Vec<u8>], x: u32, y: u32| {
        put(b"\x1b[H\x1b[J");
        for (at, line) in lines.iter().enumerate().filter(|(_, line)| !line.is_empty()) {
            put(format!("\x1b[{};1H", at + 1).as_bytes());
            put(line);
            put(b"\x1b[0m");
        }
        put(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
    };
    if state.on("alternate_on") {
        draw(&mut put, under, state.number("alternate_saved_x"), state.number("alternate_saved_y"));
        put(b"\x1b[?1049h");
    }
    draw(&mut put, screen, state.number("cursor_x"), state.number("cursor_y"));
    let (top, bottom) = (state.number("scroll_region_upper"), state.number("scroll_region_lower"));
    if (top, bottom + 1) != (0, u32::from(rows)) && bottom > top {
        // setting the region moves the cursor: it is put back
        put(format!("\x1b7\x1b[{};{}r\x1b8", top + 1, bottom + 1).as_bytes());
    }
    for (field, sequence) in [
        ("keypad_cursor_flag", "\x1b[?1h"),
        ("keypad_flag", "\x1b="),
        ("origin_flag", "\x1b7\x1b[?6h\x1b8"),
        ("mouse_standard_flag", "\x1b[?1000h"),
        ("mouse_button_flag", "\x1b[?1002h"),
        ("mouse_all_flag", "\x1b[?1003h"),
        ("mouse_sgr_flag", "\x1b[?1006h"),
        (PASTE, "\x1b[?2004h"),
    ] {
        if state.on(field) {
            put(sequence.as_bytes());
        }
    }
    for (field, sequence) in [("wrap_flag", "\x1b[?7l"), ("cursor_flag", "\x1b[?25l")] {
        if state.text(field) == "0" {
            put(sequence.as_bytes());
        }
    }
    out
}

/// The questions a program asks its terminal (what are you, where is the cursor), taken out of what is
/// shown: tmux answers them, and a second answer from the page would arrive as typing.
#[derive(Debug, Default)]
struct Questions {
    /// The start of a sequence whose end has not come yet.
    held: Vec<u8>,
    /// Whether pasted text is to be marked, where the program just said so.
    paste: Option<bool>,
}

impl Questions {
    /// The longest a sequence is waited for; what is longer is none.
    const MOST: usize = 64;

    fn without(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for byte in bytes {
            match (self.held.len(), byte) {
                (0, 0x1b) => self.held.push(*byte),
                (0, _) => out.push(*byte),
                (1, b'[') => self.held.push(*byte),
                // no such sequence, or one begins anew
                (1, 0x1b) => out.push(0x1b),
                (1, _) => {
                    out.append(&mut self.held);
                    out.push(*byte);
                }
                (length, 0x20..=0x3f) if length < Self::MOST => self.held.push(*byte),
                _ => {
                    self.held.push(*byte);
                    if question(&self.held[2..]) {
                        self.held.clear();
                    } else {
                        match &self.held[2..] {
                            b"?2004h" => self.paste = Some(true),
                            b"?2004l" => self.paste = Some(false),
                            _ => {}
                        }
                        out.append(&mut self.held);
                    }
                }
            }
        }
        out
    }
}

/// Whether a control sequence (after `ESC [`) is a question tmux answers.
fn question(sequence: &[u8]) -> bool {
    let Some((last, before)) = sequence.split_last() else { return false };
    let text = std::str::from_utf8(before).unwrap_or_default();
    match last {
        b'c' => true,
        b'n' => matches!(text, "5" | "6" | "?6"),
        b'q' => text.starts_with('>'),
        b'p' => text.ends_with('$'),
        b't' => text.split(';').next().and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (11..=21).contains(&n)),
        _ => false,
    }
}

/// A terminal as it was before any program changed it: its normal screen, its modes and its colours.
pub const AS_NEW: &[u8] =
    b"\x1b[?1049l\x1b[r\x1b[?6l\x1b[?7h\x1b[?1l\x1b>\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?25h\x1b[0m";

/// The screen and all that was above it, gone.
pub const EMPTY: &[u8] = b"\x1b[H\x1b[J\x1b[3J"; // words-ok: a terminal's code for "clear"
