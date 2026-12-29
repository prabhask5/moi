//! Drawing the screen: [`Facts`] and [`Live`] in, text out, for any width from a phone's up.
//!
//! Every line is cut or wrapped to the width, counted in characters, so nothing the terminal would wrap
//! by itself is ever printed. State is never in the colour alone.

use super::{Facts, Live, State, when};
use crate::daemon::zone::Zone;
use crate::ui::{Style, Tone, paint};

/// Wider than this, a screen is harder to read, not easier.
const WIDEST: usize = 76;
/// From here on the services stand in two columns.
const TWO_COLUMNS: usize = 72;
/// The label column of the vitals and of what happened.
const LABEL: usize = 11;
/// About one terminal's height: a screen longer than this at two columns folds as many healthy services of
/// lesser weight as it takes into one line (ARCHITECTURE.md § The whole).
const LONGEST: usize = 35;
/// The services that are never folded, healthy or not: the house depends on `dns`, and the others are
/// what the server is for.
/// devbox's line says when it sleeps and who may reach it, which "fine" does not.
const NEVER_FOLDED: [&str; 6] = ["dns", "containers", "sites", "tunnel", "backup", "devbox"];

/// Pieces of one line, each in its colour.
#[derive(Default)]
struct Line(Vec<(Option<Tone>, String)>);

/// Text from logs and containers cannot move the cursor or change the colours.
fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn length(text: &str) -> usize {
    text.chars().count()
}

fn cut(text: &str, width: usize) -> String {
    if length(text) <= width {
        return text.to_string();
    }
    let mut short: String = text.chars().take(width.saturating_sub(1)).collect();
    if width > 0 {
        short.push('…');
    }
    short
}

fn pad(text: &str, width: usize) -> String {
    let text = cut(text, width);
    let gap = " ".repeat(width - length(&text));
    text + &gap
}

impl Line {
    fn of(tone: Tone, text: impl AsRef<str>) -> Self {
        Self::default().with(tone, text)
    }

    fn with(mut self, tone: Tone, text: impl AsRef<str>) -> Self {
        self.0.push((Some(tone), clean(text.as_ref())));
        self
    }

    fn plain(mut self, text: impl AsRef<str>) -> Self {
        self.0.push((None, clean(text.as_ref())));
        self
    }

    fn length(&self) -> usize {
        self.0.iter().map(|(_, text)| length(text)).sum()
    }

    fn join(mut self, other: Self) -> Self {
        self.0.extend(other.0);
        self
    }

    /// At least `width` long.
    fn filled(self, width: usize) -> Self {
        let gap = width.saturating_sub(self.length());
        self.plain(" ".repeat(gap))
    }

    fn print(&self, style: Style, width: usize, out: &mut String) {
        let mut left = width;
        let mut text = String::new();
        // spaces at the end are no reason to cut what stands before them
        let last = self.0.iter().rposition(|(_, piece)| !piece.trim_end().is_empty()).unwrap_or(0);
        for (i, (tone, piece)) in self.0.iter().enumerate().take(last + 1) {
            let piece = cut(if i == last { piece.trim_end() } else { piece }, left);
            left -= length(&piece);
            text.push_str(&tone.map_or_else(|| piece.clone(), |tone| paint(style, tone, &piece)));
        }
        out.push_str(text.trim_end());
        out.push('\n');
    }
}

/// `text` in lines of at most `width`, at spaces where it has them; at most `most` lines.
fn wrap(text: &str, width: usize, most: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines: Vec<String> = Vec::new();
    for word in clean(text).split_whitespace() {
        let mut word = word.to_string();
        if let Some(last) = lines.last_mut()
            && length(last) + 1 + length(&word) <= width
        {
            last.push(' ');
            last.push_str(&word);
            continue;
        }
        while length(&word) > width {
            let rest: String = word.chars().skip(width).collect();
            lines.push(word.chars().take(width).collect());
            word = rest;
        }
        lines.push(word);
    }
    if lines.len() > most {
        lines.truncate(most);
        if let Some(last) = lines.last_mut() {
            *last = cut(&format!("{last} …"), width);
        }
    }
    lines
}

fn bar(percent: u64, width: usize, tone: Tone, style: Style) -> Line {
    let full = (usize::try_from(percent.min(100)).unwrap_or(0) * width + 50) / 100;
    let (on, off) = if style.unicode { ("━", "─") } else { ("#", "-") };
    Line::of(tone, on.repeat(full)).with(Tone::Dim, off.repeat(width - full))
}

/// Green, then yellow from three quarters of the limit, then red at it.
fn tone(value: u64, limit: u64) -> Tone {
    if value >= limit {
        Tone::Bad
    } else if value * 4 >= limit * 3 {
        Tone::Warn
    } else {
        Tone::Good
    }
}

/// A day as small columns. Percentages stand on nought to a hundred, so a quiet day looks quiet.
fn graph(values: &[Option<u64>]) -> String {
    const STEPS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    values.iter().map(|v| v.map_or(' ', |v| STEPS[usize::try_from(v.min(100) * 7 / 100).unwrap_or(0).min(7)])).collect()
}

fn size(bytes: u64) -> String {
    let gb = (bytes + 500_000_000) / 1_000_000_000;
    if gb >= 1000 {
        let tenths = (bytes + 50_000_000_000) / 100_000_000_000;
        if tenths.is_multiple_of(10) {
            format!("{} TB", tenths / 10)
        } else {
            format!("{}.{} TB", tenths / 10, tenths % 10)
        }
    } else {
        format!("{gb} GB")
    }
}

pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

pub fn uptime(seconds: u64) -> String {
    let n = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    match seconds {
        0..3600 => count(n(seconds / 60), "minute", "minutes"),
        3600..86_400 => count(n(seconds / 3600), "hour", "hours"),
        _ => count(n(seconds / 86_400), "day", "days"),
    }
}

/// For how long (seconds) a service that runs and has nothing to tell yet has been taking its first
/// look, while that is no longer than a boot may take to settle: the first job after a boot ends
/// minutes after the daemon started, and until then nothing is known, which is not "broken". `None`
/// once something is known, past that limit, or when the service does not run.
fn first_look(facts: &Facts, live: &Live) -> Option<i64> {
    let elapsed = live.now - facts.started;
    (facts.at == 0 && facts.started > 0 && live.running && (0..crate::restore::verify::SETTLE).contains(&elapsed))
        .then_some(elapsed)
}

/// The one sentence the server says as itself.
fn sentence(facts: &Facts, live: &Live, zone: &Zone) -> (Tone, String) {
    let up = live.uptime.map(|s| format!("I've been up {}.", uptime(s))).unwrap_or_default();
    if let Some(elapsed) = first_look(facts, live) {
        // a service installed or started on a machine long up did not start after a reboot
        let booted = live
            .uptime
            .is_some_and(|up| i64::try_from(up).is_ok_and(|up| up <= elapsed + crate::restore::verify::SETTLE));
        let starting = if booted { "Starting after a reboot" } else { "Starting" };
        let took = took(u64::try_from(elapsed).unwrap_or(0) * 1000);
        (Tone::Warn, format!("{starting} ({took}): moi is taking its first look."))
    } else if facts.at == 0 {
        (Tone::Warn, "I have nothing to tell yet.".to_string())
    } else if !live.running {
        (Tone::Bad, format!("I stopped looking at {}.", when(facts.at, live.now, zone)))
    } else if live.now > facts.stale_at {
        (Tone::Bad, format!("I haven't looked since {}.", when(facts.at, live.now, zone)))
    } else if facts.problems.len() == 1 {
        (Tone::Bad, "I need you for one thing.".to_string())
    } else if !facts.problems.is_empty() {
        (Tone::Bad, format!("I need you for {} things.", facts.problems.len()))
    } else if let Some(starting) = &facts.starting {
        // never "All is well" while a boot still settles
        let said =
            format!("Starting after a reboot ({})", took(u64::try_from(live.now - starting.since).unwrap_or(0) * 1000));
        let still = starting.still.join(if starting.total == 0 { ", " } else { "; " });
        let said = match (starting.total, still.is_empty()) {
            (0, true) => format!("{said}."),
            (0, false) => format!("{said}; still starting: {still}."),
            (_, true) => format!("{said}: {} of {} back.", starting.back, starting.total),
            (_, false) => format!("{said}: {} of {} back; still starting: {still}.", starting.back, starting.total),
        };
        (Tone::Warn, said)
    } else if facts.unchecked > 0 {
        (Tone::Warn, format!("I'm still looking around. {up}"))
    } else if facts.checks == 0 {
        (Tone::Warn, format!("Nobody asked me to check anything. {up}"))
    } else {
        (Tone::Good, format!("All is well. {up}"))
    }
}

fn header(facts: &Facts, live: &Live, zone: &Zone, style: Style, width: usize) -> Vec<Line> {
    let (mark, gap) = if style.unicode {
        (["█▀▄▀█ █▀█ █", "█ ▀ █ █▄█ █"], "   ")
    } else {
        (["moi", "   "], "   ")
    };
    let (tone, says) = sentence(facts, live, zone);
    let about: Vec<String> = [live.system.clone(), facts.address.clone().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .chain([when(live.now, live.now, zone)])
        .collect();
    let about = about.join(" · ");
    let name = |line: Line| line.with(Tone::Accent, mark[0]).plain(gap).with(Tone::Strong, &facts.server);
    let indent = || Line::default().plain("  ");
    let beside = 2 + length(mark[0]) + gap.len();
    let first = name(indent());
    let mut lines = if beside + length(&facts.server) + 3 + length(&about) <= width {
        vec![first.with(Tone::Dim, format!(" · {about}"))]
    } else {
        vec![first]
    };
    let alone = lines[0].length() == beside + length(&facts.server);
    let second = indent().with(Tone::Accent, mark[1]).plain(gap);
    // narrow: what does not fit beside the mark goes below it
    let mut sentence = wrap(&says, width.saturating_sub(beside), 1);
    if beside + length(&says) <= width {
        lines.push(second.with(tone, sentence.pop().unwrap_or_default()));
    } else {
        lines.push(second);
        lines.push(Line::default());
        lines.extend(wrap(&says, width - 2, 3).iter().map(|l| indent().with(tone, l)));
    }
    if alone {
        lines.extend(wrap(&about, width - 2, 3).iter().map(|l| indent().with(Tone::Dim, l)));
    }
    lines
}

fn problems(facts: &Facts, live: &Live, zone: &Zone, style: Style, width: usize) -> Vec<Line> {
    let cross = if style.unicode { "✗ " } else { "x " };
    let mut lines = Vec::new();
    let mut tell = |what: &str, since: Option<i64>, command: &str| {
        for (i, part) in wrap(what, width - 4, 4).iter().enumerate() {
            lines.push(Line::default().plain("  ").with(Tone::Bad, if i == 0 { cross } else { "  " }).plain(part));
        }
        let line = Line::default().plain("    ").with(Tone::Accent, command);
        lines.push(match since {
            Some(at) => line.with(Tone::Dim, format!("  since {}", when(at, live.now, zone))),
            None => line,
        });
    };
    if facts.at != 0 && !live.running {
        tell(
            "moi's service is stopped: nothing reports to Uptime Kuma, no backups run, and what is below may be old",
            None,
            "moi doctor --fix",
        );
    } else if first_look(facts, live).is_none() && (facts.at == 0 || live.now > facts.stale_at) {
        tell("moi's service is not doing its work: what is below may be old", None, "systemctl status moi");
    }
    for problem in &facts.problems {
        tell(&problem.what, problem.since, &problem.command);
    }
    lines
}

fn vitals(facts: &Facts, live: &Live, style: Style, width: usize) -> Vec<Line> {
    const VALUE: usize = 8;
    let long = bar_width(width, LABEL + VALUE);
    let drawn = style.unicode && !facts.graphs.is_empty() && 2 + LABEL + long + 2 + VALUE + super::HOURS <= width;
    let title = Line::of(Tone::Accent, "  vitals");
    let mut lines =
        vec![if drawn { title.filled(2 + LABEL + long + 2 + VALUE).with(Tone::Dim, "last 24 hours") } else { title }];
    for name in ["processor", "memory", "swap", "heat"] {
        let Some(value) = live.vitals.get(name) else { continue };
        let calm = facts.calm.iter().any(|vital| vital == name);
        let limit = if calm { 1000 } else { facts.limits.get(name).copied().unwrap_or(100) };
        let unit = if name == "heat" { " °C" } else { "%" };
        let line = Line::default()
            .plain("  ")
            .with(Tone::Dim, pad(name, LABEL))
            .join(bar(*value, long, tone(*value, limit), style))
            .plain("  ")
            .plain(pad(&format!("{value}{unit}"), VALUE));
        let day = facts.graphs.get(name).filter(|_| drawn).map(|values| graph(values)).unwrap_or_default();
        lines.push(line.with(Tone::Accent, day));
    }
    if lines.len() == 1 { Vec::new() } else { lines }
}

/// A bar beside `text` columns of label and value.
fn bar_width(width: usize, text: usize) -> usize {
    width.saturating_sub(2 + text + 2).clamp(4, 16)
}

fn disks(facts: &Facts, style: Style, width: usize) -> Vec<Line> {
    if facts.disks.is_empty() {
        return Vec::new();
    }
    let names =
        facts.disks.iter().map(|d| length(&d.mount) + 2).max().unwrap_or(0).clamp(LABEL, 24.min(width / 3).max(LABEL));
    let mut lines = vec![Line::of(Tone::Accent, "  disks")];
    for disk in &facts.disks {
        let line = Line::default().plain("  ").plain(pad(&disk.mount, names - 1)).plain(" ");
        let Some(used) = disk.used else {
            lines.push(line.with(Tone::Bad, "does not answer"));
            continue;
        };
        let full = format!("{used}% of {}", size(disk.bytes));
        let line = line.join(bar(used, bar_width(width, names + 14), tone(used, disk.limit), style)).plain("  ");
        let note = disk.note.strip_suffix('C').map_or_else(|| disk.note.clone(), |t| format!("{t} °C"));
        let line = line.plain(pad(&full, 15));
        // on a phone the note is the first to go
        let fits = line.length() + length(&note) <= width;
        lines.push(if fits { line.with(Tone::Dim, note) } else { line });
    }
    lines
}

/// The services as they are shown: with `fold` of two or more, that many of the healthy ones of lesser
/// weight, the last first, become one line at the end, "6 more are fine". A line that is not good is
/// always shown.
fn shown(facts: &Facts, fold: usize) -> Vec<super::Service> {
    let lesser = |s: &super::Service| {
        matches!(s.state, State::Good | State::Resting) && !NEVER_FOLDED.contains(&s.name.as_str())
    };
    let mut gone: Vec<usize> = facts.services.iter().enumerate().filter(|(_, s)| lesser(s)).map(|(i, _)| i).collect();
    gone.drain(..gone.len().saturating_sub(fold));
    if gone.len() < 2 {
        return facts.services.clone();
    }
    let mut kept: Vec<super::Service> =
        facts.services.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, s)| s.clone()).collect();
    kept.push(super::Service {
        name: String::new(),
        state: State::Good,
        says: format!("{} more are fine", gone.len()),
        at: None,
    });
    kept
}

fn services(facts: &Facts, live: &Live, zone: &Zone, style: Style, width: usize, fold: usize) -> Vec<Line> {
    if facts.services.is_empty() {
        return Vec::new();
    }
    let all = shown(facts, fold);
    let names = all.iter().map(|s| length(&s.name) + 1).max().unwrap_or(0).clamp(12, 16);
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let cell = (width - 2) / columns;
    // a line that does not fit its column has a row of its own, wrapped under its text: what devbox
    // says of its sleep and its devices is cut nowhere
    let whole = width - 2;
    let cells: Vec<(Line, Option<Vec<Line>>)> = all
        .iter()
        .map(|s| {
            let (tone, dot) = match (s.state, style.unicode) {
                (State::Good, true) => (Tone::Good, "●"),
                (State::Good, false) => (Tone::Good, "+"),
                (State::Bad, true) => (Tone::Bad, "✗"),
                (State::Bad, false) => (Tone::Bad, "x"),
                (State::Resting, true) => (Tone::Dim, "○"),
                (State::Resting, false) => (Tone::Dim, "-"),
                (State::Unknown, _) => (Tone::Warn, "?"),
            };
            let at = s.at.map(|at| when(at, live.now, zone)).unwrap_or_default();
            let says = [at, s.says.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
            if s.name.is_empty() {
                return (Line::of(tone, dot).plain(" ").plain(cut(&s.says, cell.saturating_sub(3))), None);
            }
            let name = cut(&s.name, names - 1);
            let head = || Line::of(tone, dot).plain(" ").with(Tone::Dim, pad(&name, names));
            let room = cell.saturating_sub(names + 3);
            let wide = (columns == 2 && length(&says) > room).then(|| {
                let text = whole.saturating_sub(names + 2);
                wrap(&says, text, 3)
                    .iter()
                    .enumerate()
                    .map(|(i, part)| {
                        let start = if i == 0 { head() } else { Line::default().plain(" ".repeat(names + 2)) };
                        start.plain(part.clone())
                    })
                    .collect()
            });
            (head().plain(cut(&says, room)), wide)
        })
        .collect();
    let mut lines = vec![Line::of(Tone::Accent, "  services")];
    let mut cells = cells.into_iter().peekable();
    while let Some((first, wide)) = cells.next() {
        if let Some(rows) = wide {
            lines.extend(rows.into_iter().map(|row| Line::default().plain("  ").join(row)));
            continue;
        }
        let mut line = Line::default().plain("  ").join(first);
        if columns == 2
            && cells.peek().is_some_and(|(_, wide)| wide.is_none())
            && let Some((second, _)) = cells.next()
        {
            line = line.filled(2 + cell).join(second);
        }
        lines.push(line);
    }
    lines
}

fn lately(facts: &Facts, live: &Live, zone: &Zone, width: usize) -> Vec<Line> {
    if facts.lately.is_empty() {
        return Vec::new();
    }
    let times: Vec<String> = facts.lately.iter().map(|e| when(e.at, live.now, zone)).collect();
    let column = times.iter().map(|t| length(t) + 2).max().unwrap_or(0).max(LABEL.min(width / 4));
    let mut lines = vec![Line::of(Tone::Accent, "  lately")];
    for (event, time) in facts.lately.iter().zip(&times) {
        let line = Line::default().plain("  ").with(Tone::Dim, pad(time, column));
        lines.push(line.plain(cut(&clean(&event.what), width.saturating_sub(2 + column))));
    }
    lines
}

fn waiting(facts: &Facts, width: usize) -> Vec<Line> {
    if facts.waiting.is_empty() {
        return Vec::new();
    }
    let parts: Vec<String> =
        facts.waiting.iter().map(|w| format!("{} {}", w.what, w.command).trim_end().to_string()).collect();
    // every command whole, on a phone too: up to five lines
    // an item may hold a comma of its own: they stand apart by semicolons
    wrap(&format!("waiting for you: {}", parts.join("; ")), width - 2, 5)
        .iter()
        .map(|l| Line::default().plain("  ").with(Tone::Warn, l))
        .collect()
}

fn commands(width: usize) -> Vec<Line> {
    let all = [("moi", "this screen"), ("moi log", "what changed"), ("moi --help", "everything else")];
    let one = all.iter().fold(Line::default(), |line, (command, what)| {
        let gap = if line.length() == 0 { "  " } else { "   " };
        line.plain(gap).with(Tone::Accent, *command).with(Tone::Dim, format!(" {what}"))
    });
    if one.length() <= width {
        return vec![one];
    }
    all.iter()
        .map(|(command, what)| Line::default().plain("  ").with(Tone::Accent, pad(command, 12)).with(Tone::Dim, *what))
        .collect()
}

/// The whole screen.
pub fn screen(facts: &Facts, live: &Live, zone: &Zone, style: Style) -> String {
    let width = style.width.clamp(20, WIDEST);
    let drawn = |fold: usize| {
        let mut out = String::from("\n");
        for block in [
            header(facts, live, zone, style, width),
            problems(facts, live, zone, style, width),
            vitals(facts, live, style, width),
            disks(facts, style, width),
            services(facts, live, zone, style, width, fold),
            lately(facts, live, zone, width),
            waiting(facts, width),
            commands(width),
        ] {
            if block.is_empty() {
                continue;
            }
            for line in &block {
                line.print(style, width, &mut out);
            }
            out.push('\n');
        }
        out
    };
    let whole = drawn(0);
    // at one column every line is its own anyway, and a phone scrolls
    if width < TWO_COLUMNS || whole.lines().count() <= LONGEST {
        return whole;
    }
    // as few as it takes: each more folded line until the screen fits, else all of them
    let lesser = facts.services.len();
    (2..=lesser).map(drawn).find(|screen| screen.lines().count() <= LONGEST).unwrap_or_else(|| drawn(lesser))
}

/// How long something took, as people say it: `4s`, `1m 38s`, `2h 5m`.
pub fn took(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}
