//! The lasting session of the terminal in a browser (ARCHITECTURE.md § SSH): what is on disk for it,
//! and the program sshd starts there (`moi ssh session`), which shows the session in the terminal.
//!
//! tmux keeps the session; it does not draw it. moi is a client in tmux's control mode (tmux(1),
//! CONTROL MODE): what the session prints reaches the browser byte for byte, and what is typed reaches
//! the session the same way, so scrolling, copying, the mouse and the colours are the browser's own, as
//! without tmux. Only on coming back does moi draw: the lines above the screen, the screen, and the
//! modes the program in it had set.

use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use serde::Serialize;

use crate::host::{Cmd, Host, Pipes, RawTerminal};
use crate::system::{self, names, names::Tool};

/// What sshd runs for the second name, and nobody else.
pub const SCRIPT: &str = "/etc/ssh/moi-browser-session";
/// tmux's server of its own, apart from any the user runs.
const SOCKET: &str = "moi-browser";
const NAME: &str = "browser";
/// The lines above the screen that are kept, and drawn again on coming back.
const HISTORY: u32 = 5000;
/// How long tmux has to answer before the terminal opens without it.
const PATIENCE: Duration = Duration::from_secs(10);
/// Without a key, a line or another device for this long, `moi ssh status` says so.
const IDLE_DAYS: i64 = 3;

// ------------------------------------------------------------------------------------------------ on disk

/// The script: the session where it can be had, and a terminal all the same where it cannot, so
/// nothing of this can keep anybody out.
pub fn script(moi: &str) -> String {
    format!(
        "#!/bin/sh\n# Written by `moi ssh up`; removed by `moi ssh down`. sshd runs this for the terminal in the browser: one\n# session, which a refresh, a closed tab or another device comes back to. `exit` ends it.\nshell=\"${{SHELL:-/bin/sh}}\"\n[ -z \"${{SSH_ORIGINAL_COMMAND:-}}\" ] || exec \"$shell\" -c \"$SSH_ORIGINAL_COMMAND\"\nif [ -t 0 ] && [ -x {moi} ] && command -v tmux >/dev/null 2>&1; then\n    {moi} ssh session && exit 0\nfi\nexec \"$shell\" -l\n"
    )
}

/// The lines of the drop-in that send `alias`, and only it, to the session.
pub fn drop_in(alias: &str) -> String {
    format!("Match User {alias}\n    ForceCommand /bin/sh {SCRIPT}\nMatch all\n")
}

/// Whose session an sshd drop-in of moi's sets up.
pub fn set_up_for(text: &str) -> Option<String> {
    text.lines().find_map(|line| line.trim().strip_prefix("Match User ")).map(|name| name.trim().to_string())
}

/// Whether systemd ends what a user left running when they log out (`KillUserProcesses=yes`; the
/// distributions moi knows ship it off): the last value wins, a drop-in over the main file.
fn ended_at_logout(host: &dyn Host) -> bool {
    let mut files = std::collections::BTreeMap::new();
    for dir in ["/usr/lib/systemd/logind.conf.d", "/run/systemd/logind.conf.d", "/etc/systemd/logind.conf.d"] {
        for name in host.read_dir(Path::new(dir)).unwrap_or_default() {
            if name.ends_with(".conf") {
                files.insert(name.clone(), format!("{dir}/{name}"));
            }
        }
    }
    std::iter::once("/etc/systemd/logind.conf".to_string())
        .chain(files.into_values())
        .filter_map(|path| host.read_to_string(Path::new(&path)).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| line.trim().strip_prefix("KillUserProcesses="))
                .map(|value| matches!(value.trim(), "yes" | "true" | "on" | "1"))
                .collect::<Vec<_>>()
        })
        .next_back()
        .unwrap_or(false)
}

/// Why this server cannot keep a session, if it cannot. tmux missing is no reason while it can be
/// installed: `moi ssh up` does that.
pub fn impossible(host: &dyn Host) -> Option<String> {
    if ended_at_logout(host) {
        return Some(
            "systemd ends what a user left running at logout here (KillUserProcesses=yes in logind.conf)".to_string(),
        );
    }
    if system::has(host, Tool::Tmux.program()) {
        return None;
    }
    let system = system::detect(host);
    let sentence = names::not_installed(&system, Tool::Tmux);
    match (names::cell(&system, Tool::Tmux), system.installer(host)) {
        (Some(_), Ok(_)) => None,
        (Some(_), Err(why)) => Some(format!("{sentence}; {why}")),
        (None, _) => Some(sentence),
    }
}

// ------------------------------------------------------------------------------------------------ what is seen from outside

/// What `moi ssh status` says about the session.
#[derive(Debug, Clone, Serialize)]
pub struct Session {
    /// The terminal in the browser comes back to its session.
    pub on: bool,
    /// Why not.
    pub why: Option<String>,
    /// The session there is now.
    pub open: Option<Open>,
    /// All of it as a line for people.
    #[serde(skip)]
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Open {
    /// Seconds since 1970.
    pub since: u64,
    pub last_used: u64,
    /// A browser shows it now.
    pub shown: bool,
    /// The program in it.
    pub runs: String,
}

/// The session `user` has now. tmux is asked as that user: its server is theirs, and root has nothing
/// to say to it.
pub fn open(host: &dyn Host, user: &str) -> Option<Open> {
    let format =
        "#{session_created} #{window_activity} #{session_activity} #{session_attached} #{pane_current_command}";
    let asked = host
        .run(&Cmd::new("runuser").args(["-u", user, "--", "tmux", "-L", SOCKET, "list-sessions", "-F", format]))
        .ok()
        .filter(crate::host::CmdOutput::success)?;
    let text = asked.stdout_str().to_string();
    let mut words = text.lines().next()?.splitn(5, ' ');
    let mut number = || words.next()?.parse::<u64>().ok();
    let (since, printed, used, shown) = (number()?, number()?, number()?, number()?);
    let runs = words.next().unwrap_or_default().trim().to_string();
    Some(Open { since, last_used: printed.max(used), shown: shown > 0, runs })
}

impl Session {
    /// `why`: what keeps the next terminal from coming back to its session.
    pub fn now(host: &dyn Host, user: &str, why: Option<String>) -> Self {
        let open = open(host, user);
        let line = match (&open, &why) {
            (None, Some(why)) => format!("each opening of the terminal in the browser is a new session: {why}"),
            (None, None) => "the terminal in the browser comes back to its session; none is open now".to_string(),
            (Some(open), why) => {
                let zone = crate::daemon::zone::load(host);
                let at = i64::try_from(open.since).unwrap_or_default();
                let idle = crate::host::unix_seconds(host.now())
                    .saturating_sub(i64::try_from(open.last_used).unwrap_or_default());
                let days = idle / 86_400;
                let state = if open.shown {
                    "open in a browser now".to_string()
                } else if days >= IDLE_DAYS {
                    format!("unused for {days} days (`exit` in it ends it; moi never does)")
                } else {
                    "waiting for you to come back".to_string()
                };
                let after = why.as_ref().map(|why| format!(". The next one does not last: {why}")).unwrap_or_default();
                format!(
                    "the terminal in the browser keeps one since {} {}, with {} in it, {state}{after}",
                    crate::monitors::day(&zone, at),
                    crate::monitors::clock(&zone, at),
                    open.runs
                )
            }
        };
        Self { on: why.is_none(), why, open, line }
    }
}

// ------------------------------------------------------------------------------------------------ the client

/// tmux as moi starts it: a client in control mode, which makes the session where there is none and
/// takes it over from whatever showed it before.
pub fn tmux(size: (u16, u16)) -> Cmd {
    let (columns, rows) = (size.0.to_string(), size.1.to_string());
    let history = HISTORY.to_string();
    // the shell in it is as in a plain terminal: it knows of no tmux, so one can be started there
    let shell = "exec env -u TMUX -u TMUX_PANE -u TERM_PROGRAM -u TERM_PROGRAM_VERSION \"$SHELL\" -l";
    let mut args: Vec<&str> = vec!["-u", "-L", SOCKET, "-f", "/dev/null", "-C", "start-server"];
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
    args.extend([";", "new-session", "-A", "-D", "-s", NAME, "-x", &columns, "-y", &rows]);
    // a tmux the user started this from is not the one asked, and a directory of its own would hide the
    // session from `moi ssh status`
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

/// How many seconds the terminal may be behind before tmux gives up what waits for it, and the session is
/// drawn again: a tab that reads nothing neither fills the memory nor makes Ctrl-C wait.
const BEHIND: u8 = 1;

/// How long after a terminal connected its size may still be the one before the page's own: a page
/// connects with a size it assumes, and says the real one once it is laid out.
const SETTLING: Duration = Duration::from_secs(10);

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
    size: (u16, u16),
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
    /// What the terminal shows goes, and all of it is drawn again: tmux gave up what the terminal was too
    /// slow for, or it was drawn for another size than the terminal has.
    again: bool,
    questions: Questions,
}

impl Client {
    /// The client, and what it asks first.
    pub fn new(size: (u16, u16)) -> (Self, String) {
        let ask =
            format!("refresh-client -C {},{}\nrefresh-client -f pause-after={BEHIND}\n{}", size.0, size.1, whole(0));
        (Self { size, ..Self::default() }, ask)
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

    /// The terminal's size, where it changed. A picture is made for one height: on a terminal of another,
    /// lines that should be above the screen are still on it, and drawing the screen wipes them. So what is
    /// not drawn yet is asked for again, and so is what was drawn while the size was `settling`.
    pub fn resized(&mut self, size: (u16, u16), settling: bool) -> Option<String> {
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return None;
        }
        self.size = size;
        let mut tell = format!("refresh-client -C {},{}\n", size.0, size.1);
        if !self.drawn || settling && self.placed {
            self.again |= self.placed;
            tell.push_str(&self.anew());
        }
        Some(tell)
    }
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
/// the screen where the browser scrolls back to them, the screen, and what the program in it had set.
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
/// shown: tmux answers them, and a second answer from the browser would arrive as typing.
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

enum Event {
    Typed(Vec<u8>),
    Said(Vec<u8>),
    /// The terminal is gone (the tab was closed).
    Closed,
    /// tmux is gone.
    Silent,
}

fn read_terminal(mut from: Box<dyn std::io::Read + Send>, to: &SyncSender<Event>) {
    let mut buffer = [0_u8; 4096];
    loop {
        match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.send(Event::Typed(buffer[..n].to_vec())).is_err() {
                    return;
                }
            }
        }
    }
    let _ = to.send(Event::Closed);
}

fn read_tmux(from: Box<dyn std::io::Read + Send>, to: &SyncSender<Event>) {
    use std::io::BufRead;
    let mut from = std::io::BufReader::new(from);
    loop {
        let mut line = Vec::new();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while line.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                    line.pop();
                }
                if to.send(Event::Said(line)).is_err() {
                    return;
                }
            }
        }
    }
    let _ = to.send(Event::Silent);
}

/// `moi ssh session`: the session on this terminal, until it ends, the terminal goes, or another one
/// takes it. `Err` before anything was shown: there is no session to be had.
pub fn run(host: &dyn Host) -> Result<(), String> {
    let terminal = host.raw_terminal().map_err(|e| format!("this is not a terminal: {e}"))?;
    let pipes = host.converse(&tmux((terminal.size)())).map_err(|e| format!("tmux cannot be started: {e}"))?;
    if show(terminal, pipes)?
        && host.run(&asked(&["has-session", "-t", &format!("={NAME}")])).is_ok_and(|out| out.success())
    {
        use std::io::Write;
        let _ = std::io::stdout().write_all(&[AS_NEW, TAKEN.as_bytes()].concat());
    }
    Ok(())
}

/// A terminal as it was before any program changed it: its normal screen, its modes and its colours.
const AS_NEW: &[u8] =
    b"\x1b[?1049l\x1b[r\x1b[?6l\x1b[?7h\x1b[?1l\x1b>\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?25h\x1b[0m";

/// The screen and all that was above it, gone.
const EMPTY: &[u8] = b"\x1b[H\x1b[J\x1b[3J"; // words-ok: a terminal's code for "clear"

/// What a terminal says whose session another one took.
const TAKEN: &str =
    "\r\nThis session went on in another tab or on another device. Refresh this page to bring it back here.\r\n";

/// tmux's server of the session, asked one thing.
fn asked(args: &[&str]) -> Cmd {
    Cmd::new("env").args(["-u", "TMUX_TMPDIR", "tmux", "-L", SOCKET]).args(args.iter().copied())
}

/// [`run`], with the terminal and tmux given. Whether tmux ended it, not the terminal.
pub fn show(terminal: RawTerminal, pipes: Pipes) -> Result<bool, String> {
    let RawTerminal { read, mut write, size, restore } = terminal;
    let Pipes { read: said, write: mut say, child } = pipes;
    // few places: where the browser is slow, tmux waits, and with it the program that prints
    let (to, events) = sync_channel(16);
    let typing = to.clone();
    std::thread::spawn(move || read_terminal(read, &typing));
    std::thread::spawn(move || read_tmux(said, &to));
    let (mut client, ask) = Client::new(size());
    let began = std::time::Instant::now();
    let mut early = Vec::new();
    let mut settled = false;
    let gone = |e: std::io::Error| format!("tmux went away: {e}");
    say.write_all(ask.as_bytes()).and_then(|()| say.flush()).map_err(gone)?;
    let end = loop {
        if !client.ready() && began.elapsed() > PATIENCE {
            return Err("tmux did not answer".to_string());
        }
        let mut commands = match events.recv_timeout(Duration::from_millis(250)) {
            // typed before the session is there: it gets it once it is
            Ok(Event::Typed(bytes)) if !client.ready() => {
                early.extend(bytes);
                String::new()
            }
            Ok(Event::Typed(bytes)) => client.typed(&bytes),
            Ok(Event::Said(line)) => {
                let heard = client.heard(&line);
                if !heard.show.is_empty() && write.write_all(&heard.show).and_then(|()| write.flush()).is_err() {
                    break false;
                }
                if heard.over {
                    break true;
                }
                let mut commands = heard.tell;
                if client.ready() && !early.is_empty() {
                    commands.push_str(&client.typed(&std::mem::take(&mut early)));
                }
                commands
            }
            Ok(Event::Closed) | Err(RecvTimeoutError::Disconnected) => break false,
            Ok(Event::Silent) if client.ready() => break false,
            Ok(Event::Silent) => return Err("tmux ended before it had a session".to_string()),
            Err(RecvTimeoutError::Timeout) => String::new(),
        };
        // looked at after whatever came: a program that prints all the time leaves no quiet moment
        if let Some(tell) = client.resized(size(), !settled || began.elapsed() < SETTLING) {
            settled = true;
            commands.push_str(&tell);
        }
        if !commands.is_empty() && say.write_all(commands.as_bytes()).and_then(|()| say.flush()).is_err() {
            break false;
        }
    };
    if !client.ready() {
        return Err("tmux ended before it had a session".to_string());
    }
    // tmux's client goes with its input; the session stays
    drop(say);
    drop(events);
    drop(child);
    drop(restore);
    Ok(end)
}
