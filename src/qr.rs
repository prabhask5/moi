//! A QR code for a terminal (ARCHITECTURE.md § Alerts): an address to scan with a phone
//! instead of typing it.
//!
//! Only what moi shows is here: bytes, error correction level L, versions 1 to 9 (up to 230 bytes,
//! which holds any address moi prints). Written out instead of taken from a crate or from `qrencode`,
//! because it is small, pure and the same on every server; `tests/suite/qr.rs` pins its output, which a
//! real decoder read.

/// For each version 1 to 9 at level L: all codewords, the error correction codewords of one block, and
/// how many blocks.
const VERSIONS: [(usize, usize, usize); 9] = [
    (26, 7, 1),
    (44, 10, 1),
    (70, 15, 1),
    (100, 20, 1),
    (134, 26, 1),
    (172, 18, 2),
    (196, 20, 2),
    (242, 24, 2),
    (292, 30, 2),
];

/// Where the alignment patterns' centres are, by version.
const ALIGNMENT: [&[usize]; 9] =
    [&[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34], &[6, 22, 38], &[6, 24, 42], &[6, 26, 46]];

/// A QR code: `size` modules a side, `true` is dark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub size: usize,
    modules: Vec<bool>,
}

impl Code {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

/// Multiply in GF(2^8) over x^8 + x^4 + x^3 + x^2 + 1.
fn multiply(a: u8, b: u8) -> u8 {
    let (mut out, mut a, mut b) = (0u8, a, b);
    while b != 0 {
        if b & 1 != 0 {
            out ^= a;
        }
        let high = a & 0x80 != 0;
        a <<= 1;
        if high {
            a ^= 0x1d;
        }
        b >>= 1;
    }
    out
}

/// The Reed-Solomon error correction codewords of one block.
fn correction(data: &[u8], count: usize) -> Vec<u8> {
    // the generator polynomial: the product of (x - 2^i), highest power left out
    let mut generator = vec![0u8; count];
    generator[count - 1] = 1;
    let mut root = 1u8;
    for _ in 0..count {
        for i in 0..count {
            generator[i] = multiply(generator[i], root);
            if i + 1 < count {
                generator[i] ^= generator[i + 1];
            }
        }
        root = multiply(root, 2);
    }
    let mut rest = vec![0u8; count];
    for byte in data {
        let factor = byte ^ rest.remove(0);
        rest.push(0);
        for (r, g) in rest.iter_mut().zip(&generator) {
            *r ^= multiply(*g, factor);
        }
    }
    rest
}

/// The codewords of the whole symbol: the data with its padding, cut into blocks, each with its
/// error correction, interleaved.
fn codewords(text: &[u8], version: usize) -> Vec<u8> {
    let (all, correcting, blocks) = VERSIONS[version - 1];
    let room = all - correcting * blocks;
    let mut bits: Vec<bool> = Vec::with_capacity(room * 8);
    let mut push = |value: usize, length: usize| {
        for i in (0..length).rev() {
            bits.push(value >> i & 1 == 1);
        }
    };
    // byte mode, the length, the bytes, the terminator
    push(4, 4);
    push(text.len(), 8);
    for byte in text {
        push(usize::from(*byte), 8);
    }
    push(0, 4.min(room * 8 - (12 + text.len() * 8)));
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut data: Vec<u8> =
        bits.chunks(8).map(|byte| byte.iter().fold(0u8, |acc, bit| acc << 1 | u8::from(*bit))).collect();
    for pad in [0xec, 0x11].iter().cycle() {
        if data.len() >= room {
            break;
        }
        data.push(*pad);
    }
    let per_block = room / blocks;
    let parts: Vec<(&[u8], Vec<u8>)> =
        data.chunks(per_block).map(|block| (block, correction(block, correcting))).collect();
    let mut out = Vec::with_capacity(all);
    for i in 0..per_block {
        out.extend(parts.iter().map(|(block, _)| block[i]));
    }
    for i in 0..correcting {
        out.extend(parts.iter().map(|(_, ec)| ec[i]));
    }
    out
}

/// A symbol being drawn: which modules are dark, and which belong to a pattern and hold no data.
struct Drawing {
    size: usize,
    dark: Vec<bool>,
    fixed: Vec<bool>,
}

impl Drawing {
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.dark[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    /// A finder pattern with its light border, centred here; what falls off the symbol is left out.
    fn finder(&mut self, cx: usize, cy: usize) {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                if x >= 0 && y >= 0 && (x as usize) < self.size && (y as usize) < self.size {
                    let ring = dx.abs().max(dy.abs());
                    self.set(x as usize, y as usize, ring != 2 && ring != 4);
                }
            }
        }
    }

    fn patterns(&mut self, version: usize) {
        let size = self.size;
        for i in 0..size {
            self.set(6, i, i % 2 == 0);
            self.set(i, 6, i % 2 == 0);
        }
        self.finder(3, 3);
        self.finder(size - 4, 3);
        self.finder(3, size - 4);
        let centres = ALIGNMENT[version - 1];
        let last = centres.len().saturating_sub(1);
        for (i, cx) in centres.iter().enumerate() {
            for (j, cy) in centres.iter().enumerate() {
                // not where a finder pattern is
                if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                    continue;
                }
                for dy in 0..5usize {
                    for dx in 0..5usize {
                        let ring = dx.abs_diff(2).max(dy.abs_diff(2));
                        self.set(cx + dx - 2, cy + dy - 2, ring != 1);
                    }
                }
            }
        }
        if version >= 7 {
            let mut rest = version;
            for _ in 0..12 {
                rest = (rest << 1) ^ ((rest >> 11) * 0x1f25);
            }
            let bits = version << 12 | rest;
            for i in 0..18 {
                let bit = bits >> i & 1 == 1;
                let (a, b) = (size - 11 + i % 3, i / 3);
                self.set(a, b, bit);
                self.set(b, a, bit);
            }
        }
        // the format's modules are kept free of data; what they say depends on the mask
        self.format(0);
    }

    /// Error correction level L and the mask, protected by a BCH code, twice.
    fn format(&mut self, mask: usize) {
        let size = self.size;
        let data = 1 << 3 | mask;
        let mut rest = data;
        for _ in 0..10 {
            rest = (rest << 1) ^ ((rest >> 9) * 0x537);
        }
        let bits = (data << 10 | rest) ^ 0x5412;
        let bit = |i: usize| bits >> i & 1 == 1;
        for i in 0..6 {
            self.set(8, i, bit(i));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 9..15 {
            self.set(14 - i, 8, bit(i));
        }
        for i in 0..8 {
            self.set(size - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set(8, size - 15 + i, bit(i));
        }
        self.set(8, size - 8, true);
    }

    /// The codewords, in the zigzag from the bottom right corner.
    fn data(&mut self, codewords: &[u8]) {
        let size = self.size;
        let mut i = 0;
        let mut right = size - 1;
        loop {
            if right == 6 {
                right = 5;
            }
            for step in 0..size {
                for x in [right, right - 1] {
                    let upward = (right + 1) & 2 == 0;
                    let y = if upward { size - 1 - step } else { step };
                    if !self.fixed[y * size + x] && i < codewords.len() * 8 {
                        self.dark[y * size + x] = codewords[i >> 3] >> (7 - (i & 7)) & 1 == 1;
                        i += 1;
                    }
                }
            }
            if right < 2 {
                break;
            }
            right -= 2;
        }
    }

    fn masked(&self, mask: usize) -> Vec<bool> {
        let size = self.size;
        let mut out = self.dark.clone();
        for y in 0..size {
            for x in 0..size {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                if flip && !self.fixed[y * size + x] {
                    out[y * size + x] ^= true;
                }
            }
        }
        out
    }
}

/// How hard a symbol is to read, by the standard's four rules: the mask with the least is taken.
fn penalty(modules: &[bool], size: usize) -> usize {
    let at = |x: usize, y: usize| modules[y * size + x];
    let mut penalty = 0;
    let finder = [true, false, true, true, true, false, true, false, false, false, false];
    for turned in [false, true] {
        let line = |a: usize| -> Vec<bool> { (0..size).map(|b| if turned { at(a, b) } else { at(b, a) }).collect() };
        for a in 0..size {
            let line = line(a);
            let mut run = 1;
            for b in 1..=size {
                if b < size && line[b] == line[b - 1] {
                    run += 1;
                } else {
                    if run >= 5 {
                        penalty += run - 2;
                    }
                    run = 1;
                }
            }
            for window in line.windows(11) {
                if window == finder || window.iter().rev().eq(finder.iter()) {
                    penalty += 40;
                }
            }
        }
    }
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            if at(x, y) == at(x + 1, y) && at(x, y) == at(x, y + 1) && at(x, y) == at(x + 1, y + 1) {
                penalty += 3;
            }
        }
    }
    let dark = modules.iter().filter(|m| **m).count();
    penalty + (dark * 20).abs_diff(modules.len() * 10) / modules.len() * 10
}

/// The QR code of a text; `None` when it is longer than 230 bytes.
pub fn encode(text: &str) -> Option<Code> {
    let bytes = text.as_bytes();
    let version = (1..=9).find(|v| {
        let (all, correcting, blocks) = VERSIONS[v - 1];
        bytes.len() + 2 <= all - correcting * blocks
    })?;
    let size = 17 + 4 * version;
    let mut drawing = Drawing { size, dark: vec![false; size * size], fixed: vec![false; size * size] };
    drawing.patterns(version);
    drawing.data(&codewords(bytes, version));
    let mut best: Option<(usize, Vec<bool>)> = None;
    for mask in 0..8 {
        drawing.format(mask);
        let modules = drawing.masked(mask);
        let penalty = penalty(&modules, size);
        if best.as_ref().is_none_or(|(least, _)| penalty < *least) {
            best = Some((penalty, modules));
        }
    }
    best.map(|(_, modules)| Code { size, modules })
}

/// The margin around a drawn code, in modules.
const MARGIN: usize = 2;

/// The two modules of every character of a drawn code, line by line: whether the upper one and the lower
/// one are light.
fn cells(code: &Code) -> Vec<Vec<(bool, bool)>> {
    let side = code.size + 2 * MARGIN;
    let light = |x: usize, y: usize| {
        let inside = (MARGIN..MARGIN + code.size).contains(&x) && (MARGIN..MARGIN + code.size).contains(&y);
        !(inside && code.dark(x - MARGIN, y - MARGIN))
    };
    let line = |y: usize| (0..side).map(|x| (light(x, y), y + 1 < side && light(x, y + 1))).collect();
    (0..side).step_by(2).map(line).collect()
}

/// The code as lines for a terminal: two modules in the height of one character, a margin of two
/// modules around it, light modules drawn (as `qrencode -t UTF8` and devbox draw them: on the dark
/// background most terminals have, that is dark on light, which every scanner reads).
#[must_use]
pub fn terminal(code: &Code) -> String {
    let mut out = String::new();
    for line in cells(code) {
        out.extend(line.into_iter().map(|cell| match cell {
            (true, true) => '█',
            (true, false) => '▀',
            (false, true) => '▄',
            (false, false) => ' ',
        }));
        out.push('\n');
    }
    out
}

/// The same in black and white whatever the terminal's own colours are. The background of a character fills
/// its whole line, also the space many terminals leave between two, which cuts [`terminal`]'s blocks apart.
#[must_use]
pub fn coloured(code: &Code) -> String {
    let shade = |light: bool| if light { 231 } else { 16 };
    let mut out = String::new();
    for line in cells(code) {
        let mut last = None;
        for (upper, lower) in line {
            if last != Some((upper, lower)) {
                out.push_str(&format!("\x1b[38;5;{};48;5;{}m", shade(lower), shade(upper)));
                last = Some((upper, lower));
            }
            out.push(if upper == lower { ' ' } else { '▄' });
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

/// The code for where moi writes now: in colour where stdout has it.
#[must_use]
pub fn drawn(code: &Code) -> String {
    if crate::ui::current().style().color { coloured(code) } else { terminal(code) }
}
