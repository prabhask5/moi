//! Homepage's `services.yaml` as text: what groups and cards it holds and on which lines, and the three
//! changes moi makes to it (a card more, a card less, another address), each of which touches the lines
//! of that card and leaves every other byte where it was.
//!
//! Spec: ARCHITECTURE.md § Homepage (The file is edited as text). Not `crate::yaml`: that reader gives
//! values and forgets where they stood; this one keeps the places and gives up on what it cannot place.
//! Nothing here quotes the file in a message: widget keys and passwords stand in it.

use std::fmt;
use std::ops::Range;

/// The comment on the line of a group moi made. A group that carries it goes with its last card; take
/// the comment away and the group is the owner's.
pub const MARK: &str = "made by moi: goes when its last card goes";

/// A card: what Homepage calls a service.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub icon: Option<String>,
    /// `href`.
    pub address: Option<String>,
    /// `container`, with `server`: the Docker server of `docker.yaml` it runs on.
    pub container: Option<String>,
    pub server: Option<String>,
    /// `siteMonitor`: what Homepage asks instead, for what is not a container.
    pub site_monitor: Option<String>,
    /// The line of its name, counted from 1; 0 for a card that is not in a file.
    pub line: usize,
}

/// A group with its cards in the order of the file, and the groups inside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub line: usize,
    /// It carries [`MARK`].
    pub ours: bool,
    pub cards: Vec<Card>,
    pub groups: Vec<Group>,
}

/// Why nothing was read or changed. The reasons are fixed texts: no part of the file is repeated.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("line {line}: {why}")]
    NotUnderstood { line: usize, why: &'static str },
    #[error("no card begins on line {0}")]
    NoCard(usize),
    #[error("a card needs a name, a group, and an address, a container or a site to watch")]
    NoContent,
    #[error("the change would leave a file moi cannot read")]
    Unsafe,
}

fn stop<T>(line: usize, why: &'static str) -> Result<T, Refused> {
    Err(Refused::NotUnderstood { line: line + 1, why })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Blank,
    Comment,
    Content,
    /// A line of a `|` or `>` text: content, whatever it looks like.
    Inside,
}

struct Line {
    start: usize,
    /// Where its text ends, and where the next line begins: they differ by the line ending.
    end: usize,
    next: usize,
    indent: usize,
    kind: Kind,
}

/// A value on its key's line.
struct Field {
    /// The bytes of the value, quotes included; empty and right behind the colon when there is none.
    span: Range<usize>,
    quote: Option<char>,
    value: Option<String>,
}

struct Node {
    name: String,
    head: usize,
    /// Its last line of content.
    last: usize,
    dash: usize,
    /// Column of the name.
    key: usize,
    /// Byte of the colon behind the name.
    colon: usize,
    what: What,
}

enum What {
    Group { children: Vec<Node>, inner: Option<usize>, empty_list: bool, ours: bool },
    Card { body: Option<usize>, href: Option<Field>, container: Option<Field>, card: Card },
}

/// A `services.yaml` that was understood from its first line to its last.
pub struct Services {
    text: String,
    lines: Vec<Line>,
    /// Where the text begins: behind a byte order mark.
    begin: usize,
    top: Vec<Node>,
    groups: Vec<Group>,
}

impl fmt::Debug for Services {
    /// Without the text: it holds the keys of widgets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Services").field("lines", &self.lines.len()).field("groups", &self.groups).finish()
    }
}

struct Head {
    name: String,
    key: usize,
    colon: usize,
    empty_list: bool,
    ours: bool,
}

/// A quoted text from its opening quote: what it says and how many bytes it takes. `None`: it does not
/// end on this line.
fn quoted(text: &str) -> Option<(String, usize)> {
    let quote = text.chars().next()?;
    let mut out = String::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == quote {
            if quote == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') {
                chars.next();
                out.push('\'');
                continue;
            }
            return Some((out, i + 1));
        }
        if quote == '"' && c == '\\' {
            let (_, escaped) = chars.next()?;
            let digits = match escaped {
                'x' => 2,
                'u' => 4,
                _ => 0,
            };
            if digits > 0 {
                let code: String = chars.by_ref().take(digits).map(|(_, d)| d).collect();
                out.push(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32)?);
                continue;
            }
            out.push(match escaped {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '0' => '\0',
                other => other,
            });
            continue;
        }
        out.push(c);
    }
    None
}

/// Where a comment begins in what follows a value or a name: only spaces before it. `None`: something
/// else stands there.
fn only_comment(rest: &str) -> Option<&str> {
    let trimmed = rest.trim_start();
    if trimmed.is_empty() {
        return Some("");
    }
    (trimmed.starts_with('#') && trimmed.len() < rest.len()).then_some(trimmed)
}

/// A plain text up to its comment (` #`) or the end of the line.
fn plain(text: &str) -> &str {
    let mut previous = ' ';
    for (i, c) in text.char_indices() {
        if c == '#' && previous.is_whitespace() {
            return text[..i].trim_end();
        }
        previous = c;
    }
    text.trim_end()
}

/// `name:` at the start of `text`: the name, the place of its colon, and what follows the colon.
fn key(text: &str) -> Result<(String, usize, &str), &'static str> {
    if text.starts_with(['"', '\'']) {
        let (name, len) = quoted(text).ok_or("a name in quotes that do not close on its line")?;
        let after = &text[len..];
        let colon = len + (after.len() - after.trim_start().len());
        let rest = text[colon..].strip_prefix(':').ok_or("no colon behind a name in quotes")?;
        if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            return Err("no space behind the colon of a name");
        }
        return Ok((name, colon, rest));
    }
    if text.starts_with(['[', '{', '&', '*', '!', '|', '>', '%', '@', '`', '?', ',', '#']) || text.starts_with("- ") {
        return Err("a name written in a way moi does not read (an anchor, a tag, a `?` or a list on one line)");
    }
    let mut found = None;
    for (i, c) in text.char_indices() {
        if c == ':' && text[i + 1..].chars().next().is_none_or(|n| n == ' ' || n == '\t') {
            found = Some(i);
            break;
        }
        if c == '#' && i > 0 && text[..i].ends_with([' ', '\t']) {
            break;
        }
    }
    let colon = found.ok_or("a line that is not `name:`")?;
    let name = text[..colon].trim_end();
    if name.is_empty() {
        return Err("a name that is empty");
    }
    Ok((name.to_string(), colon, &text[colon + 1..]))
}

/// A text that opens a `|` or `>` block: the lines under it are its text, comments included.
fn opens_block(text: &str) -> bool {
    let text = plain(text);
    let Some(word) = text.split_whitespace().next_back() else { return false };
    let mut chars = word.chars();
    if !matches!(chars.next(), Some('|' | '>')) || word.len() > 3 || !chars.all(|c| matches!(c, '+' | '-' | '1'..='9'))
    {
        return false;
    }
    let before = text[..text.len() - word.len()].trim_end();
    before.ends_with(':') || before == "-"
}

/// How a text is written as a YAML value or name: plain where a reader takes that for the same text.
pub(super) fn scalar(text: &str, quote: Option<char>) -> String {
    let control = text.chars().any(breaks_a_line);
    match quote {
        Some('\'') if !control => return format!("'{}'", text.replace('\'', "''")),
        None if plain_is_safe(text) => return text.to_string(),
        _ => {}
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if breaks_a_line(c) => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What may not stand in a text as it is: control characters, and what YAML takes for the end of a line
/// or of a file's mark.
fn breaks_a_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
}

fn plain_is_safe(text: &str) -> bool {
    const WORDS: [&str; 11] = ["true", "false", "yes", "no", "on", "off", "null", "y", "n", "~", "nan"];
    let Some(first) = text.chars().next() else { return false };
    let number = (first.is_ascii_digit() || matches!(first, '+' | '-' | '.'))
        && text.chars().all(|c| {
            c.is_ascii_hexdigit()
                || matches!(c, 'x' | 'X' | 'o' | 'O' | '_' | ':' | '.' | '+' | '-' | 'i' | 'n' | 'f' | 'I' | 'N' | 'F')
        });
    !(text != text.trim()
        || first.is_ascii_punctuation() && !matches!(first, '/' | '(' | '_' | '.' | '+' | '$')
        || number
        || text.ends_with(':')
        || text.contains(": ")
        || text.contains(" #")
        || text.chars().any(breaks_a_line)
        || WORDS.contains(&text.to_ascii_lowercase().as_str()))
}

struct Reader<'a> {
    text: &'a str,
    lines: &'a [Line],
    at: usize,
}

impl<'a> Reader<'a> {
    /// The next line of content at or after the current one.
    fn peek(&mut self) -> Option<usize> {
        while self.lines.get(self.at).is_some_and(|l| l.kind != Kind::Content) {
            self.at += 1;
        }
        (self.at < self.lines.len()).then_some(self.at)
    }

    fn rest(&self, line: usize) -> &'a str {
        let l = &self.lines[line];
        &self.text[l.start + l.indent..l.end]
    }

    /// The last line of content before `line`.
    fn before(&self, line: usize, least: usize) -> usize {
        (least..line).rev().find(|i| matches!(self.lines[*i].kind, Kind::Content | Kind::Inside)).unwrap_or(least)
    }

    /// `- name:` on this line.
    fn head(&self, line: usize) -> Result<Head, Refused> {
        let l = &self.lines[line];
        let rest = self.rest(line);
        let Some(after) = rest.strip_prefix('-') else { return stop(line, "a list is expected here: `- name:`") };
        if after.trim().is_empty() {
            return stop(line, "a `-` alone on its line");
        }
        let spaces = after.len() - after.trim_start_matches(' ').len();
        if spaces == 0 || after[spaces..].starts_with('\t') {
            return stop(line, "no space behind a `-`, or a tab");
        }
        let (name, colon, follows) = key(&after[spaces..]).or_else(|why| stop(line, why))?;
        let key_column = l.indent + 1 + spaces;
        let colon = l.start + key_column + colon;
        let (empty_list, comment) = match follows.strip_prefix(" []") {
            Some(behind) => (true, only_comment(behind)),
            None if follows.trim_start().starts_with('[') => {
                return stop(
                    line,
                    "a list on one line: moi reads only an empty one, written ` []` right behind the colon",
                );
            }
            None => (false, only_comment(follows)),
        };
        let Some(comment) = comment else {
            return stop(
                line,
                "something stands behind the name on its line: a group or a card begins with `- name:` alone",
            );
        };
        let ours = comment.trim_start_matches('#').trim() == MARK;
        Ok(Head { name, key: key_column, colon, empty_list, ours })
    }

    /// The entries of a group whose `-` stands at `dash`: a list further in, or nothing.
    fn entries(&mut self, dash: usize, key: usize) -> Result<(Vec<Node>, Option<usize>), Refused> {
        let Some(first) = self.peek().filter(|l| self.lines[*l].indent > dash) else { return Ok((Vec::new(), None)) };
        let inner = self.lines[first].indent;
        if inner < key {
            return stop(first, "indented less than the name of the group above it");
        }
        if !self.rest(first).starts_with('-') {
            return stop(first, "under a group stands something that is not a list of cards");
        }
        let mut nodes = Vec::new();
        while let Some(line) = self.peek() {
            let indent = self.lines[line].indent;
            if indent <= dash {
                break;
            }
            if indent != inner {
                return stop(line, "indented differently from the entries above it");
            }
            nodes.push(self.entry(line, false)?);
        }
        Ok((nodes, Some(inner)))
    }

    /// The group or card that begins on `line`.
    fn entry(&mut self, line: usize, group: bool) -> Result<Node, Refused> {
        let head = self.head(line)?;
        let dash = self.lines[line].indent;
        self.at = line + 1;
        let below = self.peek().filter(|l| self.lines[*l].indent > dash);
        let list_below = below.is_some_and(|l| self.rest(l).starts_with('-'));
        let what = if group || list_below || head.empty_list {
            if let Some(below) = below.filter(|_| head.empty_list) {
                return stop(below, "lines under a group that is written as an empty list");
            }
            if let Some(below) = below.filter(|_| !list_below) {
                return stop(below, "under a group stands something that is not a list of cards");
            }
            let (children, inner) = self.entries(dash, head.key)?;
            What::Group { children, inner, empty_list: head.empty_list, ours: head.ours }
        } else {
            self.card(line, &head, below)?
        };
        let last = self.before(self.at.min(self.lines.len()), line);
        Ok(Node { name: head.name, head: line, last, dash, key: head.key, colon: head.colon, what })
    }

    /// The keys under a card's name.
    fn card(&mut self, line: usize, head: &Head, below: Option<usize>) -> Result<What, Refused> {
        let dash = self.lines[line].indent;
        let mut card = Card { name: head.name.clone(), line: line + 1, ..Card::default() };
        let Some(first) = below else { return Ok(What::Card { body: None, href: None, container: None, card }) };
        let body = self.lines[first].indent;
        if body == head.key {
            return stop(
                first,
                "a key beside the card's name instead of under it: indent the card's lines further than its name",
            );
        }
        if body < head.key {
            return stop(first, "indented less than the name of the card above it");
        }
        let mut href = None;
        let mut container = None;
        let mut seen: Vec<String> = Vec::new();
        while let Some(at) = self.peek() {
            let indent = self.lines[at].indent;
            if indent <= dash {
                break;
            }
            self.at = at + 1;
            if indent > body {
                continue;
            }
            if indent < body {
                return stop(at, "indented less than the lines of the card above it");
            }
            let rest = self.rest(at);
            if rest.starts_with('-') && rest[1..].chars().next().is_none_or(|c| c == ' ') {
                return stop(at, "a list where the keys of a card are expected");
            }
            let (name, colon, follows) = key(rest).or_else(|why| stop(at, why))?;
            if seen.contains(&name) {
                return stop(at, "a key that the card has already");
            }
            let value = follows.trim_start();
            let colon = self.lines[at].start + indent + colon;
            let from = colon + 1 + (follows.len() - value.len());
            let known = matches!(name.as_str(), "href" | "icon" | "container" | "server" | "siteMonitor");
            let field = self.value(at, value, colon..from, known)?;
            seen.push(name.clone());
            let Some(field) = field else { continue };
            match name.as_str() {
                "icon" => card.icon = field.value,
                "container" => {
                    card.container.clone_from(&field.value);
                    container = Some(field);
                }
                "server" => card.server = field.value,
                "siteMonitor" => card.site_monitor = field.value,
                _ => {
                    card.address.clone_from(&field.value);
                    href = Some(field);
                }
            }
        }
        Ok(What::Card { body: Some(body), href, container, card })
    }

    /// The value behind a key of a card. Any value must end on its line or stand under it; one of the
    /// keys moi reads must be a text on its line.
    fn value(&mut self, line: usize, value: &str, at: Range<usize>, known: bool) -> Result<Option<Field>, Refused> {
        let deeper = self.peek().is_some_and(|l| self.lines[l].indent > self.lines[line].indent);
        let (colon, from) = (at.start, at.end);
        if let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let Some((text, len)) = quoted(value) else {
                return stop(line, "a text in quotes that does not end on its line");
            };
            if only_comment(&value[len..]).is_none() {
                return stop(line, "something stands behind the closing quote");
            }
            if !known {
                return Ok(None);
            }
            return Ok(Some(Field { span: from..from + len, quote: Some(quote), value: Some(text) }));
        }
        let text = plain(value);
        if text.starts_with(['[', '{']) && !text.starts_with("{{") {
            let (mut depth, mut inside) = (0i32, None);
            for c in text.chars() {
                match (inside, c) {
                    (None, '"' | '\'') => inside = Some(c),
                    (Some(q), c) if q == c => inside = None,
                    (None, '[' | '{') => depth += 1,
                    (None, ']' | '}') => depth -= 1,
                    _ => {}
                }
            }
            if depth != 0 || inside.is_some() {
                return stop(line, "a list or a mapping in brackets that does not end on its line");
            }
            if known {
                return stop(
                    line,
                    "a list or a mapping where moi expects a text (href, icon, container, server, siteMonitor)",
                );
            }
            return Ok(None);
        }
        if !known {
            return Ok(None);
        }
        if text.starts_with(['&', '*', '!', '|', '>']) {
            return stop(
                line,
                "an anchor, a reference, a tag or a block where moi expects a text on the line (href, icon, container, server, siteMonitor)",
            );
        }
        if deeper {
            return stop(
                line,
                "a value that goes on under its line where moi expects a text on the line (href, icon, container, server, siteMonitor)",
            );
        }
        if text.is_empty() {
            return Ok(Some(Field { span: colon + 1..colon + 1, quote: None, value: None }));
        }
        let value = (text != "~" && text != "null").then(|| text.to_string());
        Ok(Some(Field { span: from..from + text.len(), quote: None, value }))
    }
}

/// Cut the text into lines and say what each is.
fn lines(text: &str, begin: usize) -> Result<Vec<Line>, Refused> {
    let mut out: Vec<Line> = Vec::new();
    let mut start = begin;
    // the indentation of the line that opened a `|` or `>` text, while its lines last
    let mut block: Option<usize> = None;
    while start < text.len() {
        let next = text[start..].find('\n').map_or(text.len(), |i| start + i + 1);
        let ended = text[start..next].ends_with('\n');
        let end = next - usize::from(ended) - usize::from(ended && text[start..next].ends_with("\r\n"));
        let content = &text[start..end];
        let number = out.len();
        if content.contains('\r') {
            return stop(number, "a carriage return inside a line");
        }
        let indent = content.len() - content.trim_start_matches(' ').len();
        let rest = &content[indent..];
        let kind = if rest.trim().is_empty() {
            Kind::Blank
        } else if block.is_some_and(|opened| indent > opened) {
            Kind::Inside
        } else if rest.trim_start().starts_with('#') {
            Kind::Comment
        } else if rest.starts_with('\t') {
            return stop(number, "a tab in the indentation");
        } else {
            Kind::Content
        };
        if kind == Kind::Content || kind == Kind::Comment {
            block = (kind == Kind::Content && opens_block(rest)).then_some(indent);
        }
        out.push(Line { start, end, next, indent, kind });
        start = next;
    }
    Ok(out)
}

fn view(nodes: &[Node]) -> (Vec<Card>, Vec<Group>) {
    let (mut cards, mut groups) = (Vec::new(), Vec::new());
    for node in nodes {
        match &node.what {
            What::Card { card, .. } => cards.push(card.clone()),
            What::Group { children, ours, .. } => {
                let (inner_cards, inner_groups) = view(children);
                groups.push(Group {
                    name: node.name.clone(),
                    line: node.head + 1,
                    ours: *ours,
                    cards: inner_cards,
                    groups: inner_groups,
                });
            }
        }
    }
    (cards, groups)
}

/// Read a `services.yaml`. What is not understood is an error that names the line where the reading
/// stopped; a file is understood whole or not at all.
pub fn parse(text: &str) -> Result<Services, Refused> {
    let begin = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let lines = lines(text, begin)?;
    let mut reader = Reader { text, lines: &lines, at: 0 };
    let mut top = Vec::new();
    let mut indent = None;
    let mut started = false;
    while let Some(line) = reader.peek() {
        let l = &lines[line];
        let rest = reader.rest(line).trim_end();
        if l.indent == 0 && (rest == "---" || rest.starts_with("--- ") || rest == "...") {
            if started || rest != "---" {
                return stop(line, "a second document, or text behind `---`: moi reads one list of groups");
            }
            started = true;
            reader.at = line + 1;
            continue;
        }
        started = true;
        if *indent.get_or_insert(l.indent) != l.indent {
            return stop(line, "indented differently from the group above it");
        }
        if !rest.starts_with('-') {
            return stop(line, "the file is not a list of groups (`- name:` with the cards under it)");
        }
        top.push(reader.entry(line, true)?);
    }
    let (_, groups) = view(&top);
    Ok(Services { text: text.to_string(), lines, begin, top, groups })
}

/// Where a card is: the entries it stands among, its place among them, and the group above.
struct Place<'a> {
    siblings: &'a [Node],
    index: usize,
    parent: Option<&'a Node>,
    /// The parent is a group of the file's own list.
    parent_on_top: bool,
}

fn find<'a>(nodes: &'a [Node], parent: Option<&'a Node>, depth: usize, head: usize) -> Option<Place<'a>> {
    for (index, node) in nodes.iter().enumerate() {
        match &node.what {
            What::Card { .. } if node.head == head => {
                return Some(Place { siblings: nodes, index, parent, parent_on_top: depth == 1 });
            }
            What::Group { children, .. } => {
                if let Some(found) = find(children, Some(node), depth + 1, head) {
                    return Some(found);
                }
            }
            What::Card { .. } => {}
        }
    }
    None
}

impl Services {
    /// The groups of the file, in its order.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// The text that was read.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Every card of the file, also those of groups inside groups, in its order.
    pub fn cards(&self) -> Vec<&Card> {
        fn walk<'a>(groups: &'a [Group], out: &mut Vec<&'a Card>) {
            for group in groups {
                out.extend(&group.cards);
                walk(&group.groups, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.groups, &mut out);
        out.sort_by_key(|card| card.line);
        out
    }

    fn eol(&self, line: usize) -> &str {
        &self.text[self.lines[line].end..self.lines[line].next]
    }

    fn blank(&self, line: usize) -> bool {
        self.lines.get(line).is_some_and(|l| l.kind == Kind::Blank)
    }

    /// The distance from a group's `-` to its entries, and from a card's `-` to its keys, as this file
    /// has them: near `near` first, then anywhere, then four and four.
    fn habits(&self, near: Option<&Node>) -> (usize, usize) {
        fn walk(nodes: &[Node], inner_by: &mut Option<usize>, body_by: &mut Option<usize>) {
            for node in nodes {
                match &node.what {
                    What::Group { children, inner, .. } => {
                        if let Some(inner) = inner {
                            inner_by.get_or_insert(inner - node.dash);
                        }
                        walk(children, inner_by, body_by);
                    }
                    What::Card { body: Some(body), .. } => {
                        body_by.get_or_insert(body - node.dash);
                    }
                    What::Card { .. } => {}
                }
            }
        }
        let (mut inner, mut body) = (None, None);
        if let Some(near) = near {
            walk(std::slice::from_ref(near), &mut inner, &mut body);
        }
        walk(&self.top, &mut inner, &mut body);
        (inner.unwrap_or(4), body.unwrap_or(4))
    }

    /// Whether the last two of these entries have an empty line between them.
    fn spaced(&self, nodes: &[Node]) -> Option<bool> {
        let [.., before, last] = nodes else { return None };
        Some((before.last + 1..last.head).any(|l| self.blank(l)))
    }

    /// The edit that puts `new` lines behind line `after` (or at the very beginning).
    fn insert(&self, after: Option<usize>, new: &[String]) -> (Range<usize>, String) {
        let Some(after) = after else {
            let eol = self.lines.first().map(|_| self.eol(0)).filter(|e| !e.is_empty()).unwrap_or("\n");
            return (self.begin..self.begin, new.iter().map(|l| format!("{l}{eol}")).collect());
        };
        let at = self.lines[after].next;
        let eol = self.eol(after);
        if !eol.is_empty() {
            return (at..at, new.iter().map(|l| format!("{l}{eol}")).collect());
        }
        // the last line has no end: the new last line has none either
        let eol = if after > 0 && !self.eol(after - 1).is_empty() { self.eol(after - 1) } else { "\n" };
        (at..at, new.iter().map(|l| format!("{eol}{l}")).collect())
    }

    /// The edit that takes lines `first..=last` away: with the empty lines above them when what goes was
    /// the last of its list, else with those below.
    fn cut(&self, mut first: usize, mut last: usize, last_of_list: bool) -> (Range<usize>, String) {
        if last_of_list {
            while first > 0 && self.blank(first - 1) {
                first -= 1;
            }
        } else {
            while self.blank(last + 1) {
                last += 1;
            }
        }
        let mut start = self.lines[first].start;
        if self.eol(last).is_empty() && first > 0 {
            start = self.lines[first - 1].end;
        }
        (start..self.lines[last].next, String::new())
    }

    fn apply(&self, mut edits: Vec<(Range<usize>, String)>) -> Result<String, Refused> {
        edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        let mut text = self.text.clone();
        for (range, new) in edits {
            text.replace_range(range, &new);
        }
        // what moi wrote must read as well as what it found
        parse(&text).map_err(|_| Refused::Unsafe)?;
        Ok(text)
    }

    /// The file with this card at the end of the group of this name: the first of the file's own groups
    /// that is called so, or a new one behind the last, which carries [`MARK`].
    pub fn add(&self, group: &str, card: &Card) -> Result<String, Refused> {
        if card.name.is_empty()
            || group.is_empty()
            || [&card.address, &card.container, &card.site_monitor].iter().all(|v| v.is_none())
        {
            return Err(Refused::NoContent);
        }
        let found = self.top.iter().find(|node| node.name == group);
        let (inner_by, body_by) = self.habits(found);
        let render = |dash: usize| {
            let mut out = vec![format!("{}- {}:", " ".repeat(dash), scalar(&card.name, None))];
            let keys = [
                ("icon", &card.icon),
                ("href", &card.address),
                ("server", &card.server),
                ("container", &card.container),
                ("siteMonitor", &card.site_monitor),
            ];
            for (key, value) in keys {
                if let Some(value) = value {
                    out.push(format!("{}{key}: {}", " ".repeat(dash + body_by.max(3)), scalar(value, None)));
                }
            }
            out
        };
        let mut edits = Vec::new();
        match found {
            Some(Node { what: What::Group { children, inner: Some(inner), .. }, .. }) if !children.is_empty() => {
                let spaced = self.spaced(children).or_else(|| self.spaced_anywhere(&self.top)).unwrap_or(false);
                let mut new = if spaced { vec![String::new()] } else { Vec::new() };
                new.extend(render(*inner));
                edits.push(self.insert(children.last().map(|c| c.last), &new));
            }
            Some(node) => {
                if let What::Group { empty_list: true, .. } = node.what {
                    edits.push((node.colon + 1..node.colon + 4, String::new()));
                }
                edits.push(self.insert(Some(node.head), &render((node.dash + inner_by).max(node.key))));
            }
            None => {
                let dash = self.top.first().map_or(0, |n| n.dash);
                let spaced = self.spaced(&self.top).unwrap_or(!self.top.is_empty());
                let mut new = if spaced { vec![String::new()] } else { Vec::new() };
                new.push(format!("{}- {}: # {MARK}", " ".repeat(dash), scalar(group, None)));
                new.extend(render(dash + inner_by.max(2)));
                let after = match self.top.last() {
                    Some(last) => Some(last.last),
                    None => (0..self.lines.len()).rev().find(|l| !self.blank(*l)),
                };
                edits.push(self.insert(after, &new));
            }
        }
        self.apply(edits)
    }

    fn spaced_anywhere(&self, nodes: &[Node]) -> Option<bool> {
        nodes.iter().find_map(|node| match &node.what {
            What::Group { children, .. } => self.spaced(children).or_else(|| self.spaced_anywhere(children)),
            What::Card { .. } => None,
        })
    }

    /// The file without the card that begins on this line. A group that is left empty goes too when it
    /// carries [`MARK`]; any other stays, as an empty list.
    pub fn remove(&self, line: usize) -> Result<String, Refused> {
        let place = line.checked_sub(1).and_then(|head| find(&self.top, None, 0, head)).ok_or(Refused::NoCard(line))?;
        let node = &place.siblings[place.index];
        let last_of_list = place.index + 1 == place.siblings.len();
        let mut edits = Vec::new();
        match place.parent {
            Some(parent) if place.siblings.len() == 1 => {
                if place.parent_on_top && matches!(parent.what, What::Group { ours: true, .. }) {
                    let last = self.top.last().is_some_and(|n| n.head == parent.head);
                    edits.push(self.cut(parent.head, parent.last, last));
                } else {
                    // a group with nothing under it is a file Homepage cannot show
                    edits.push(self.cut(node.head, node.last, true));
                    edits.push((parent.colon + 1..parent.colon + 1, " []".to_string()));
                }
            }
            _ => edits.push(self.cut(node.head, node.last, last_of_list)),
        }
        self.apply(edits)
    }

    /// The file with this address on the card that begins on this line: in the place of the one it has,
    /// written the way that one is, or as a new first line under the card's name.
    /// The text with the `container:` of the card at `line` set to `container`, where it stands;
    /// nothing else of the card changes. A card without one is refused: moi only puts one right.
    pub fn set_container(&self, line: usize, container: &str) -> Result<String, Refused> {
        let place = line.checked_sub(1).and_then(|head| find(&self.top, None, 0, head)).ok_or(Refused::NoCard(line))?;
        let What::Card { container: Some(field), .. } = &place.siblings[place.index].what else {
            return Err(Refused::NoCard(line));
        };
        let edit = if field.span.is_empty() {
            (field.span.clone(), format!(" {}", scalar(container, None)))
        } else {
            (field.span.clone(), scalar(container, field.quote))
        };
        self.apply(vec![edit])
    }

    /// The card at `line` asks `url` instead of showing a container: its `container:` line becomes
    /// `siteMonitor: <url>`, or goes where the card has a `siteMonitor` already.
    pub fn monitor_instead(&self, line: usize, url: &str) -> Result<String, Refused> {
        let place = line.checked_sub(1).and_then(|head| find(&self.top, None, 0, head)).ok_or(Refused::NoCard(line))?;
        let node = &place.siblings[place.index];
        let What::Card { container: Some(field), card, .. } = &node.what else {
            return Err(Refused::NoCard(line));
        };
        let at = self
            .lines
            .iter()
            .position(|l| (l.start..=l.end).contains(&field.span.start))
            .ok_or(Refused::NoCard(line))?;
        let edit = if card.site_monitor.is_some() {
            self.cut(at, at, false)
        } else {
            let from = self.lines[at].start + self.lines[at].indent;
            (from..self.lines[at].end, format!("siteMonitor: {}", scalar(url, None)))
        };
        self.apply(vec![edit])
    }

    /// The card at `line` without its `container:` line; nothing else of the card changes.
    pub fn without_container(&self, line: usize) -> Result<String, Refused> {
        let place = line.checked_sub(1).and_then(|head| find(&self.top, None, 0, head)).ok_or(Refused::NoCard(line))?;
        let What::Card { container: Some(field), .. } = &place.siblings[place.index].what else {
            return Err(Refused::NoCard(line));
        };
        let at = self
            .lines
            .iter()
            .position(|l| (l.start..=l.end).contains(&field.span.start))
            .ok_or(Refused::NoCard(line))?;
        self.apply(vec![self.cut(at, at, false)])
    }

    pub fn set_address(&self, line: usize, address: &str) -> Result<String, Refused> {
        let place = line.checked_sub(1).and_then(|head| find(&self.top, None, 0, head)).ok_or(Refused::NoCard(line))?;
        let node = &place.siblings[place.index];
        let What::Card { body, href, .. } = &node.what else { return Err(Refused::NoCard(line)) };
        let edit = match href {
            Some(field) if field.span.is_empty() => (field.span.clone(), format!(" {}", scalar(address, None))),
            Some(field) => (field.span.clone(), scalar(address, field.quote)),
            None => {
                let indent = body.unwrap_or((node.dash + self.habits(place.parent).1).max(node.key + 2));
                self.insert(Some(node.head), &[format!("{}href: {}", " ".repeat(indent), scalar(address, None))])
            }
        };
        self.apply(vec![edit])
    }
}
