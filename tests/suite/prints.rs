//! The 20 pictures of moi's pages, from the shapes they are made of. Each is an everyday object built
//! from simple solids, lit like a photograph, and kept in `src/mcp/assets/prints.bin` as a small grey
//! picture and the flat shapes its colours are cut to. The page's script prints them in dots
//! (ARCHITECTURE.md § The connector, The look).
//!
//! `MOI_UPDATE_GOLDEN=1 cargo test --test suite prints::` draws the file again (a few minutes); without
//! it, the test draws each object small and fails when the file no longer shows it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::many_single_char_names)]

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::ops::{Add, Mul, Sub};

use cestmoi::mcp::prints::Picture;

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/mcp/assets/prints.bin");
/// The side of a grey picture in the file.
const SIDE: usize = 96;

// ------------------------------------------------------------------------------- points and solids

#[derive(Clone, Copy)]
struct V(f32, f32, f32);

impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k, self.2 * k)
    }
}

impl V {
    fn dot(self, o: V) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn unit(self) -> V {
        self * (1.0 / self.len())
    }
    fn turn_x(self, a: f32) -> V {
        let (s, c) = a.sin_cos();
        V(self.0, c * self.1 - s * self.2, s * self.1 + c * self.2)
    }
    fn turn_y(self, a: f32) -> V {
        let (s, c) = a.sin_cos();
        V(c * self.0 + s * self.2, self.1, -s * self.0 + c * self.2)
    }
    fn turn_z(self, a: f32) -> V {
        let (s, c) = a.sin_cos();
        V(c * self.0 - s * self.1, s * self.0 + c * self.1, self.2)
    }
}

/// How far a point is from a box of half sides `a`, `b`, `c`, its edges rounded by `r`.
fn cuboid(p: V, a: f32, b: f32, c: f32, r: f32) -> f32 {
    let q = V(p.0.abs() - a + r, p.1.abs() - b + r, p.2.abs() - c + r);
    V(q.0.max(0.0), q.1.max(0.0), q.2.max(0.0)).len() + q.0.max(q.1.max(q.2)).min(0.0) - r
}

fn rod(p: V, a: V, b: V, r: f32) -> f32 {
    let (pa, ba) = (p - a, b - a);
    (pa - ba * (pa.dot(ba) / ba.dot(ba)).clamp(0.0, 1.0)).len() - r
}

/// A flat outline at distance `flat`, given a thickness of `2h` along `z`.
fn thick(flat: f32, z: f32, h: f32, r: f32) -> f32 {
    let (x, y) = (flat + r, z.abs() - h + r);
    x.max(y).min(0.0) + x.max(0.0).hypot(y.max(0.0)) - r
}

/// A disc facing us, and a cylinder standing up.
fn disc(p: V, radius: f32, h: f32, r: f32) -> f32 {
    thick(p.0.hypot(p.1) - radius, p.2, h, r)
}
fn post(p: V, radius: f32, h: f32, r: f32) -> f32 {
    thick(p.0.hypot(p.2) - radius, p.1, h, r)
}
fn ring(p: V, radius: f32, r: f32) -> f32 {
    (p.0.hypot(p.1) - radius).hypot(p.2) - r
}

fn blend(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn outline(points: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let (mut d, mut sign) = (1e9_f32, 1.0);
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let ((ax, ay), (bx, by)) = (points[i], points[j]);
        let (ex, ey, wx, wy) = (bx - ax, by - ay, x - ax, y - ay);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        d = d.min((wx - ex * t).powi(2) + (wy - ey * t).powi(2));
        let (above, below, left) = (y >= ay, y < by, ex * wy > ey * wx);
        if (above && below && left) || (!above && !below && !left) {
            sign = -sign;
        }
        j = i;
    }
    sign * d.sqrt()
}

/// The nearest solid so far, and what it is made of: 1 to 5, a material of its object.
struct Near {
    d: f32,
    of: u8,
}

impl Near {
    fn or(&mut self, d: f32, of: u8) {
        if d < self.d {
            (self.d, self.of) = (d, of);
        }
    }
}

const TAU: f32 = std::f32::consts::TAU;

/// The object at `p`, in its own space: about 1 to each side of the middle.
#[allow(clippy::too_many_lines)] // one arm an object
fn solid(what: Picture, p: V) -> Near {
    let V(x, y, z) = p;
    let mut n = Near { d: 9.0, of: 0 };
    match what {
        Picture::Phone => {
            let body = [(-0.78, -0.66), (0.78, -0.66), (0.50, 0.16), (-0.50, 0.16)];
            n.or(thick(outline(&body, x, y) - 0.06, z + (y + 0.2) * 0.42, 0.42, 0.10) * 0.88, 1);
            let d = V(x, y + 0.27, z - 0.50).turn_x(0.40);
            let step = TAU / 11.0;
            let hole = ((d.1.atan2(d.0) - 0.3) / step).round().max(-5.0) * step + 0.3;
            let hole = (d.0 - 0.232 * hole.cos()).hypot(d.1 - 0.232 * hole.sin()) - 0.052;
            n.or(disc(d, 0.335, 0.05, 0.02).max(-hole.max(-d.2 - 0.02)), 3);
            n.or(disc(d - V(0.0, 0.0, 0.05), 0.125, 0.03, 0.02), 2);
            n.or(cuboid(V(x.abs() - 0.34, y - 0.27, z + 0.10), 0.07, 0.13, 0.10, 0.04), 1);
            let t = V(x, y - 0.10, z + 0.05);
            let bar = ((t.0 * 0.80).hypot(t.1 + 0.62) - 1.0).hypot(t.2 * 1.15) - 0.115;
            let bar = (bar.max(x.abs() - 0.80) * 0.8).max(-t.1);
            let ends = post(V(x.abs() - 0.74, y - 0.27, z + 0.05), 0.225, 0.13, 0.06);
            n.or(blend(bar, ends, 0.10), 2);
        }
        Picture::Key => {
            n.or(ring(V(x + 0.58, y, z), 0.30, 0.105), 1);
            n.or(rod(p, V(-0.2, 0.0, 0.0), V(0.92, 0.0, 0.0), 0.085), 2);
            n.or(post((p - V(-0.12, 0.0, 0.0)).turn_z(TAU / 4.0), 0.13, 0.05, 0.02), 1);
            for (at, a, b) in [((0.80, -0.20), 0.075, 0.17), ((0.58, -0.16), 0.065, 0.13), ((0.69, -0.10), 0.18, 0.05)]
            {
                n.or(cuboid(p - V(at.0, at.1, 0.0), a, b, 0.05, 0.015), 2);
            }
        }
        Picture::Lock => {
            let hole = (x.hypot(y + 0.22) - 0.095).min((x.abs() - 0.045).max((y + 0.22).max(-y - 0.52)));
            n.or(cuboid(p - V(0.0, -0.30, 0.0), 0.58, 0.48, 0.22, 0.10).max(-hole.max(-z + 0.06)), 1);
            let q = p - V(0.0, 0.30, 0.0);
            let shackle = if q.1 > 0.0 { ring(q, 0.36, 0.10) } else { (x.abs() - 0.36).hypot(z) - 0.10 };
            n.or(shackle.max(-y - 0.1), 2);
        }
        Picture::Pencil => {
            let hex = (y.abs() * 0.866 + z.abs() * 0.5).max(z.abs()) - 0.135;
            n.or(hex.max((-x - 0.52).max(x - 0.62)), 1);
            let cone = (y.hypot(z) - 0.150 * (x + 0.96) / 0.44) * 0.93;
            let tip = cone.max(hex).max(x + 0.50);
            if x > -0.82 {
                n.or(tip.max(-x - 0.84), 3);
            } else {
                n.or(tip.max(-x - 0.96), 4);
            }
            let q = V(y, x - 0.70, z);
            n.or(post(q, 0.15 + 0.008 * (x * 90.0).sin(), 0.09, 0.01), 4);
            n.or(post(q - V(0.0, 0.17, 0.0), 0.142, 0.10, 0.05), 2);
        }
        Picture::Match => {
            n.or(cuboid(p - V(0.0, -0.34, 0.0), 0.085, 0.52, 0.085, 0.010), 3);
            n.or((V(x, (y - 0.20) * 0.74, z).len() - 0.175) * 0.8, 1);
            let f = p - V(0.02 * (y * 5.0).sin(), 0.50, 0.05);
            let wide = 0.330 * (1.0 - ((f.1 + 0.05) / 0.62).clamp(0.0, 1.0));
            let flame = (f.0.hypot(f.2) - wide * 0.95) * 0.7;
            let flame = -blend(-flame, (f.1 + 0.20) * 0.7, 0.22);
            n.or(flame.max(f.1 - 0.56), 5);
        }
        Picture::Loupe => {
            let q = p - V(0.0, 0.28, 0.0);
            n.or(ring(q, 0.50, 0.085), 1);
            n.or((q.2.abs() - 0.03).max(q.0.hypot(q.1) - 0.50), 5);
            n.or(rod(p, V(0.0, -0.28, 0.0), V(0.0, -0.38, 0.0), 0.075), 3);
            n.or(post(p - V(0.0, -0.68, 0.0), 0.115, 0.32, 0.06), 2);
        }
        Picture::Scissors => {
            let blade = [(-0.075, -0.12), (0.085, -0.12), (0.085, 0.45), (-0.045, 1.0), (-0.075, 0.98)];
            for side in [-1.0, 1.0] {
                let q = V(x * side, y, z - 0.035 * side).turn_z(0.30);
                n.or(thick(outline(&blade, q.0, q.1), q.2, 0.030, 0.006), 3);
                n.or(rod(q, V(0.0, -0.08, 0.0), V(-0.01, -0.40, 0.0), 0.062), 1);
                n.or(ring(V(q.0 + 0.06, (q.1 + 0.66) * 0.80, q.2), 0.215, 0.072) * 0.85, 1);
            }
            n.or(disc(p, 0.065, 0.10, 0.02), 4);
        }
        Picture::Envelope => {
            let sheet = cuboid(p, 0.92, 0.60, 0.05, 0.02);
            n.or(sheet, 1);
            let in_from_side = 1.0 - x.abs() / 0.92;
            let flap = cuboid(p - V(0.0, 0.0, 0.045), 0.90, 0.585, 0.035, 0.02);
            n.or(flap.max((0.60 - 0.80 * in_from_side - y) * 0.7), 2);
            if y < 0.05 && x.abs() < 0.88 {
                n.or((sheet - 0.012).max((y + 0.58 - in_from_side * 0.60).abs() * 0.75 - 0.010), 1);
            }
            let q = p - V(0.0, -0.19, 0.085);
            n.or(disc(q, 0.150 + 0.012 * (q.1.atan2(q.0) * 9.0).sin(), 0.035, 0.03), 3);
        }
        Picture::Plug => {
            let body = [(-0.36, 0.20), (0.36, 0.20), (0.34, -0.22), (0.16, -0.46), (-0.16, -0.46), (-0.34, -0.22)];
            n.or(thick(outline(&body, x, y) - 0.05, z, 0.24, 0.10), 1);
            n.or(cuboid(p - V(0.0, 0.27, 0.0), 0.33, 0.045, 0.20, 0.02), 2);
            n.or(cuboid(V(x.abs() - 0.17, y - 0.52, z), 0.050, 0.27, 0.026, 0.01), 3);
            for i in 0..4_u8 {
                let i = f32::from(i);
                n.or(post(p - V(0.0, -0.56 - i * 0.085, 0.0), 0.125 - 0.012 * i, 0.028, 0.015), 2);
            }
            let cord = 0.16 * ((y + 0.9) * 4.2).sin() * ((-0.86 - y) * 4.0).clamp(0.0, 1.0);
            n.or(((x - cord).hypot(z) - 0.058).max((y + 0.82).max(-y - 1.02)) * 0.8, 2);
        }
        Picture::Bell => {
            let r = x.hypot(z);
            let side = [
                (0.0, 0.62),
                (0.14, 0.60),
                (0.27, 0.50),
                (0.35, 0.30),
                (0.39, 0.0),
                (0.44, -0.26),
                (0.55, -0.46),
                (0.68, -0.56),
                (0.68, -0.64),
                (0.0, -0.64),
            ];
            n.or((outline(&side, r, y) - 0.02) * 0.9, 1);
            n.or((p - V(0.0, -0.72, 0.0)).len() - 0.15, 2);
            n.or(ring(p - V(0.0, 0.74, 0.0), 0.105, 0.045), 2);
            n.or((r - 0.445).hypot(y + 0.22) - 0.022, 2);
        }
        Picture::Computer => {
            n.or(cuboid(p - V(0.0, 0.20, -0.12), 0.66, 0.52, 0.40, 0.09), 1);
            let frame = cuboid(p - V(0.0, 0.25, 0.28), 0.52, 0.36, 0.05, 0.07);
            n.or(frame.max(-cuboid(p - V(0.0, 0.25, 0.36), 0.45, 0.29, 0.09, 0.07)), 1);
            let glass = (p - V(0.0, 0.25, -1.55)).len() - 1.82;
            n.or(glass.max(cuboid(p - V(0.0, 0.25, 0.24), 0.46, 0.30, 0.06, 0.05)), 3);
            n.or(cuboid(p - V(0.44, -0.20, 0.29), 0.09, 0.022, 0.03, 0.01), 4);
            n.or(cuboid(p - V(0.0, -0.40, -0.10), 0.38, 0.09, 0.28, 0.04), 1);
            let k = (p - V(0.0, -0.62, 0.45)).turn_x(-0.22);
            n.or(cuboid(k, 0.72, 0.055, 0.27, 0.04), 2);
            let across = (k.0 / 0.115).clamp(-5.0, 5.0).round() * 0.115;
            let down = ((k.2 / 0.115).clamp(-1.5, 1.5) - 0.5).round() * 0.115 + 0.0575;
            n.or(cuboid(V(k.0 - across, k.1 - 0.065, k.2 - down), 0.046, 0.03, 0.046, 0.014), 3);
        }
        Picture::Sign => {
            n.or(post(p - V(0.0, -0.05, -0.05), 0.062, 0.92, 0.02), 4);
            let arrow = [(-0.62, 0.17), (0.48, 0.17), (0.76, 0.0), (0.48, -0.17), (-0.62, -0.17)];
            let q = (p - V(0.03, 0.50, 0.05)).turn_y(0.10);
            n.or(thick(outline(&arrow, q.0, q.1), q.2, 0.045, 0.015), 1);
            let q = p - V(-0.02, 0.02, 0.06);
            let q = V(-q.0, q.1, q.2).turn_y(0.16);
            n.or(thick(outline(&arrow, q.0, q.1), q.2, 0.045, 0.015), 2);
            n.or(cuboid(p - V(-0.08, 0.50, 0.10), 0.36, 0.022, 0.014, 0.005), 4);
            n.or(cuboid(p - V(0.08, 0.02, 0.11), 0.36, 0.022, 0.014, 0.005), 4);
        }
        Picture::Tunnel => {
            let q = p - V(0.0, -0.22, 0.0);
            let arch = q.1 > 0.0;
            let r = if arch { q.0.hypot(q.1) } else { q.0.abs() };
            let floor = -q.1 - 0.62;
            let stones = if arch { q.1.atan2(q.0) / (TAU / 2.0) * 9.0 } else { q.1 * 3.2 };
            let joint = (stones - stones.round()).abs();
            let joint = if arch { joint * 0.24 } else { joint / 3.2 };
            let wall = thick((r - 0.82).max(0.52 - r).max(floor), q.2, 0.30, 0.025);
            n.or(wall.max(-(joint - 0.016).max(-(q.2 - 0.27))), 1);
            n.or((r - 0.54).max(floor).max((q.2 + 0.26).abs() - 0.03), 4);
            n.or(cuboid(q - V(0.0, -0.60, 0.06), 0.50, 0.02, 0.30, 0.0), 3);
            n.or(cuboid(q - V(0.0, -0.578, 0.20), 0.035, 0.012, 0.09, 0.004), 4);
            n.or(cuboid(q - V(0.0, -0.578, -0.08), 0.035, 0.012, 0.09, 0.004), 4);
        }
        Picture::Tag => {
            let label = [(-0.86, 0.0), (-0.48, 0.42), (0.80, 0.42), (0.80, -0.42), (-0.48, -0.42)];
            let flat = (outline(&label, x, y) - 0.04).max(0.10 - (x + 0.52).hypot(y));
            n.or(thick(flat, z, 0.045, 0.02), 1);
            n.or(ring(p - V(-0.52, 0.0, 0.05), 0.135, 0.032), 3);
            for (at, half) in [((0.20, 0.19), 0.36), ((0.20, 0.0), 0.36), ((0.14, -0.19), 0.28)] {
                n.or(cuboid(p - V(at.0, at.1, 0.05), half, 0.028, 0.016, 0.006), 4);
            }
            let s = p - V(-0.52, 0.06, 0.06);
            let along = (-s.0 / 0.42).clamp(0.0, 1.0);
            let string = ((s.1 - 0.62 * along * along).hypot(s.2) - 0.026) * 0.5;
            n.or(string.max((s.0 - 0.02).max(-s.0 - 0.42)), 2);
        }
        Picture::Door => {
            let frame = cuboid(p, 0.56, 0.92, 0.09, 0.01);
            n.or(frame.max(-cuboid(p - V(0.0, -0.08, 0.0), 0.44, 0.90, 0.3, 0.005)), 2);
            n.or(cuboid(p - V(0.0, -0.05, -0.10), 0.45, 0.87, 0.02, 0.0), 4);
            let q = (p - V(-0.44, -0.05, 0.02)).turn_y(0.75) - V(0.43, 0.0, 0.0);
            let leaf = cuboid(q, 0.43, 0.86, 0.035, 0.01)
                .max(-cuboid(q - V(0.0, 0.40, 0.05), 0.27, 0.30, 0.04, 0.02))
                .max(-cuboid(q - V(0.0, -0.38, 0.05), 0.27, 0.34, 0.04, 0.02));
            n.or(leaf, 1);
            n.or((q - V(0.35, 0.0, 0.09)).len() - 0.062, 3);
        }
        Picture::Bricks => {
            let course = ((y / 0.29).clamp(-2.5, 2.5) - 0.5).round() + 0.5;
            #[allow(clippy::cast_possible_truncation)]
            let c = (course + 10.5) as i32;
            let shift = if c % 2 == 1 { 0.0 } else { 0.265 };
            for i in -3..=3_i16 {
                let middle = f32::from(i) * 0.53 + shift;
                let (l, r) = ((middle - 0.25).max(-0.86), (middle + 0.25).min(0.86));
                if r - l < 0.12 {
                    continue;
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                let out = ((f32::from(i) * 7.0 + course * 3.0 + 40.0) as i32 % 3) as f32 * 0.022;
                let brick = cuboid(p - V(f32::midpoint(l, r), course * 0.29, out), (r - l) / 2.0, 0.128, 0.17, 0.022);
                #[allow(clippy::cast_possible_truncation)]
                let odd = (i32::from(i) * 5 + (course * 2.0 + 9.0) as i32 * 3) % 4 == 0;
                n.or(brick, if odd { 2 } else { 1 });
            }
            n.or(cuboid(p, 0.84, 0.69, 0.13, 0.0), 4);
        }
        Picture::Box => {
            n.or(cuboid(p, 0.62, 0.50, 0.62, 0.012), 1);
            n.or(cuboid(p, 0.13, 0.512, 0.632, 0.004).max(-y + 0.14), 2);
            n.or(cuboid(p - V(0.32, -0.26, 0.62), 0.17, 0.12, 0.012, 0.004), 3);
            n.or((z.abs() - 0.008).max(cuboid(p, 0.61, 0.508, 0.61, 0.0)), 4);
        }
        Picture::Bulb => {
            let glass = (p - V(0.0, 0.28, 0.0)).len() - 0.50;
            n.or(blend(glass, post(p - V(0.0, -0.28, 0.0), 0.20, 0.20, 0.05), 0.36), 1);
            let thread = 0.018 * ((y + 0.60) * 58.0 + x.atan2(z)).sin();
            n.or((post(p - V(0.0, -0.60, 0.0), 0.205, 0.17, 0.03) - thread) * 0.8, 2);
            n.or(post(p - V(0.0, -0.80, 0.0), 0.10, 0.05, 0.03), 3);
        }
        Picture::Safe => {
            n.or(cuboid(p, 0.72, 0.66, 0.50, 0.06), 1);
            n.or(cuboid(p - V(0.0, 0.0, 0.50), 0.58, 0.52, 0.05, 0.04), 2);
            let q = p - V(-0.12, 0.05, 0.58);
            n.or(disc(q, 0.25, 0.05, 0.02), 3);
            n.or(disc(q - V(0.0, 0.0, 0.05), 0.10, 0.05, 0.02), 1);
            let step = TAU / 12.0;
            let mark = q.turn_z(-(q.1.atan2(q.0) / step).round() * step);
            if mark.0 > 0.0 {
                n.or(cuboid(mark - V(0.20, 0.0, 0.055), 0.035, 0.010, 0.010, 0.003), 4);
            }
            n.or(rod(p - V(0.38, 0.02, 0.60), V(0.0, -0.17, 0.0), V(0.0, 0.17, 0.0), 0.045), 3);
            n.or(cuboid(V(x.abs() - 0.48, y + 0.72, z), 0.10, 0.09, 0.38, 0.02), 2);
        }
        Picture::Ticket => {
            let depth = z - 0.16 * (x * 2.4).cos() + 0.1;
            let hole = (x - 0.42).hypot((y / 0.11 - (y / 0.11).round()) * 0.11) - 0.022;
            let flat = cuboid(V(x, y, 0.0), 0.92, 0.44, 1.0, 0.02).max(0.13 - (x.abs() - 0.92).hypot(y)).max(-hole);
            n.or(thick(flat, depth, 0.022, 0.005) * 0.85, if x > 0.42 { 2 } else { 1 });
            let (r, step) = ((x + 0.22).hypot(y), TAU / 5.0);
            let a = y.atan2(x + 0.22) - TAU / 4.0;
            let a = (a - (a / step).round() * step).abs();
            let star = (r * a.cos() - 0.25) * 0.519 + r * a.sin() * 0.855;
            n.or(thick(star * 0.9, depth - 0.02, 0.012, 0.003) * 0.8, 3);
        }
    }
    n
}

/// How each object is held: tipped towards us, turned, and leaning.
fn held(what: Picture) -> (f32, f32, f32) {
    match what {
        Picture::Phone => (0.24, -0.22, 0.0),
        Picture::Key => (0.35, -0.30, 0.70),
        Picture::Lock => (0.12, -0.42, 0.0),
        Picture::Pencil => (0.35, 0.25, 0.80),
        Picture::Match => (0.05, 0.5, -0.30),
        Picture::Loupe => (0.22, -0.38, 0.70),
        Picture::Scissors => (0.18, -0.20, -0.12),
        Picture::Envelope => (0.30, -0.32, -0.14),
        Picture::Plug => (0.18, -0.45, 0.42),
        Picture::Bell => (0.10, -0.25, -0.16),
        Picture::Computer => (0.22, -0.42, 0.0),
        Picture::Sign => (0.06, -0.22, 0.0),
        Picture::Tunnel => (0.16, -0.36, 0.0),
        Picture::Tag => (0.10, -0.25, 0.20),
        Picture::Door => (0.10, 0.22, 0.0),
        Picture::Bricks => (0.20, -0.45, 0.0),
        Picture::Box => (0.50, -0.68, 0.0),
        Picture::Bulb => (0.05, -0.3, 0.28),
        Picture::Safe => (0.18, -0.42, 0.0),
        Picture::Ticket => (0.18, -0.22, 0.20),
    }
}

/// Which ink each material takes: `a` the main colour, `b` the second, `l` the light one, `.` none.
fn cut_to(what: Picture) -> &'static [u8] {
    match what {
        Picture::Key | Picture::Lock | Picture::Bell => b"ab",
        Picture::Pencil => b"ablb",
        Picture::Match => b"b.l.a",
        Picture::Loupe => b"abbl",
        Picture::Scissors => b"a.lb",
        Picture::Computer | Picture::Sign | Picture::Tag | Picture::Box => b"abll",
        Picture::Tunnel => b"a.ll",
        Picture::Bricks => b"abb",
        Picture::Phone | Picture::Envelope | Picture::Plug | Picture::Door => b"abl",
        Picture::Safe | Picture::Ticket => b"abl",
        Picture::Bulb => b"ab.",
    }
}

// ------------------------------------------------------------------------------- the photograph

/// How light a point seen at (`u`, `w`) is, 0 to 1, and its material; `None` where nothing is.
fn seen(what: Picture, u: f32, w: f32) -> Option<(f32, u8)> {
    let (tip, turn, lean) = held(what);
    let at = |p: V| solid(what, p.turn_z(-lean).turn_x(-tip).turn_y(turn));
    let far = |p: V| at(p).d;
    let from = V(u * 0.82, w * 0.82, 4.0);
    let ray = V(u * 0.045, w * 0.045, -1.0).unit();
    let mut t = 1.5;
    let mut of = 0;
    for _ in 0..260 {
        let n = at(from + ray * t);
        if n.d < 0.0006 {
            of = n.of;
            break;
        }
        t += n.d * 0.8;
        if t >= 7.0 {
            break;
        }
    }
    if of == 0 {
        return None;
    }
    let p = from + ray * t;
    let e = 0.0016;
    let n = V(
        far(p + V(e, 0.0, 0.0)) - far(p - V(e, 0.0, 0.0)),
        far(p + V(0.0, e, 0.0)) - far(p - V(0.0, e, 0.0)),
        far(p + V(0.0, 0.0, e)) - far(p - V(0.0, 0.0, e)),
    )
    .unit();
    // one lamp up on the left, with its shadow; a weak one on the right; the corners darker
    let (lamp, fill) = (V(-0.58, 0.62, 0.80).unit(), V(0.9, 0.05, 0.35).unit());
    let (mut lit, mut q) = (1.0_f32, 0.02);
    for _ in 0..60 {
        let d = far(p + lamp * q);
        if d < 0.0008 {
            lit = 0.0;
            break;
        }
        lit = lit.min(14.0 * d / q);
        q += d.clamp(0.01, 0.15);
        if q >= 3.0 {
            break;
        }
    }
    let mut corner = 0.0;
    for i in 1..=5_u8 {
        let r = 0.045 * f32::from(i);
        corner += (r - far(p + n * r)) / f32::from(i);
    }
    let open = (1.0 - 1.9 * corner).clamp(0.0, 1.0);
    let eye = V(0.0, 0.0, 1.0);
    let shine = n.dot((lamp + eye).unit()).max(0.0).powi(46) * lit;
    let glint = n.dot((V(0.7, 0.5, 0.6).unit() + eye).unit()).max(0.0).powi(60) * 0.35;
    let rim = (1.0 - n.2.max(0.0)).powf(2.5);
    let own = match (what, of) {
        (Picture::Tunnel, 4) => 0.02,
        (Picture::Door, 4) => 0.05,
        (Picture::Computer, 3) => 0.92,
        (_, 1) => 0.62,
        (_, 2) => 0.66,
        (_, 3) => 0.86,
        (_, 4) => 0.34,
        _ => 1.0,
    };
    let light = match (what, of) {
        (Picture::Match, 5) => 1.05 - 0.55 * rim,
        (Picture::Loupe, 5) => {
            let slant = u + w * 0.7;
            0.78 + if slant > 0.35 && slant < 0.50 { 0.5 } else { 0.0 } - if w < 0.05 { 0.25 } else { 0.0 }
        }
        _ => {
            own * (0.10 * open + 0.98 * n.dot(lamp).max(0.0) * lit + 0.16 * n.dot(fill).max(0.0) * open)
                + 0.65 * shine
                + glint
                - 0.10 * rim
        }
    };
    Some((light.clamp(0.0, 1.0), of))
}

/// A square picture of `side`: how light each point is, and its material (0: nothing).
struct Photo {
    side: usize,
    light: Vec<f32>,
    of: Vec<u8>,
}

/// Photograph `what` through the square from (`cx`, `cy`), `half` to each side, `fine` × `fine` rays a point.
#[allow(clippy::cast_precision_loss)]
fn photograph(what: Picture, side: usize, fine: usize, (cx, cy, half): (f32, f32, f32)) -> Photo {
    let mut photo = Photo { side, light: vec![1.0; side * side], of: vec![0; side * side] };
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut hits, mut count) = (0.0, 0_u16, [0_u16; 6]);
            for s in 0..fine * fine {
                let at = |i: usize, s: usize| (i as f32 + (s as f32 + 0.5) / fine as f32) / side as f32 * 2.0 - 1.0;
                if let Some((light, of)) = seen(what, cx + at(x, s % fine) * half, cy - at(y, s / fine) * half) {
                    sum += light;
                    hits += 1;
                    count[usize::from(of)] += 1;
                }
            }
            if hits > 0 {
                photo.light[y * side + x] = (sum / f32::from(hits)).powf(0.80);
            }
            if usize::from(hits) * 2 >= fine * fine {
                let most = (1..6).max_by_key(|i| (count[*i], 6 - i)).unwrap();
                photo.of[y * side + x] = u8::try_from(most).unwrap();
            }
        }
    }
    photo
}

/// The square that holds the object with a margin: its middle, and half its side.
#[allow(clippy::cast_precision_loss)]
fn framing(what: Picture, side: usize) -> (f32, f32, f32) {
    let wide = photograph(what, side, 1, (0.0, 0.0, 1.35));
    let (mut l, mut r, mut t, mut b) = (side, 0, side, 0);
    for (i, of) in wide.of.iter().enumerate() {
        if *of > 0 {
            (l, r, t, b) = (l.min(i % side), r.max(i % side), t.min(i / side), b.max(i / side));
        }
    }
    let at = |i: f32| (i / side as f32 * 2.0 - 1.0) * 1.35;
    let (l, r, t, b) = (at(l as f32), at(r as f32 + 1.0), at(t as f32), at(b as f32 + 1.0));
    (f32::midpoint(l, r), -f32::midpoint(t, b), (r - l).max(b - t) / 2.0 / 0.86)
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn blurred(from: &[f32], side: usize, sigma: f32) -> Vec<f32> {
    let reach = (sigma * 3.0).ceil() as isize;
    let weights: Vec<f32> = (-reach..=reach).map(|i| (-(i as f32).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let total: f32 = weights.iter().sum();
    let pass = |from: &[f32], step: usize, across: usize| {
        let mut out = vec![0.0; from.len()];
        for line in 0..side {
            for i in 0..side {
                let mut sum = 0.0;
                for (w, off) in weights.iter().zip(-reach..=reach) {
                    let j = (i as isize + off).clamp(0, side as isize - 1) as usize;
                    sum += w * from[line * across + j * step];
                }
                out[line * across + i * step] = sum / total;
            }
        }
        out
    };
    pass(&pass(from, 1, side), side, 1)
}

/// How dark each point is printed: the photograph stretched to its own lights and shadows, a little
/// sharpened, its edge kept so that the object holds together on a colour of its own.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn darkness(photo: &Photo) -> Vec<f32> {
    let side = photo.side;
    let mut on: Vec<f32> = photo.light.iter().zip(&photo.of).filter(|(_, of)| **of > 0).map(|(l, _)| *l).collect();
    on.sort_by(f32::total_cmp);
    let part = |q: f32| on[((on.len() - 1) as f32 * q) as usize];
    let (lo, hi) = (part(0.03), part(0.90));
    let tone: Vec<f32> = photo.light.iter().map(|l| ((l - lo) / (hi - lo + 1e-6)).clamp(0.0, 1.0).powf(0.78)).collect();
    let scale = side as f32 / 512.0;
    let (near, wide) = (blurred(&tone, side, (1.2 * scale).max(0.3)), blurred(&tone, side, 14.0 * scale));
    let inside = shrunk(&photo.of.iter().map(|of| *of > 0).collect::<Vec<_>>(), side, 2);
    (0..side * side)
        .map(|i| {
            if photo.of[i] == 0 {
                return 0.0;
            }
            let dark = 1.0 - (near[i] + 0.55 * (near[i] - wide[i])).clamp(0.0, 1.0);
            if inside[i] { dark } else { dark.max(0.55) }
        })
        .collect()
}

/// `from` averaged down to `side`.
#[allow(clippy::cast_precision_loss)]
fn smaller(from: &[f32], was: usize, side: usize) -> Vec<f32> {
    let k = was / side;
    let mut out = vec![0.0; side * side];
    for y in 0..side * k {
        for x in 0..side * k {
            out[y / k * side + x / k] += from[y * was + x] / (k * k) as f32;
        }
    }
    out
}

// ------------------------------------------------------------------------------- the cut shapes

fn grown(mask: &[bool], side: usize, by: usize) -> Vec<bool> {
    let pass = |from: &[bool], step: usize, across: usize| {
        let mut out = vec![false; from.len()];
        for line in 0..side {
            for i in 0..side {
                out[line * across + i * step] =
                    (i.saturating_sub(by)..=(i + by).min(side - 1)).any(|j| from[line * across + j * step]);
            }
        }
        out
    };
    pass(&pass(mask, 1, side), side, 1)
}

fn shrunk(mask: &[bool], side: usize, by: usize) -> Vec<bool> {
    let not: Vec<bool> = mask.iter().map(|m| !m).collect();
    grown(&not, side, by).iter().map(|m| !m).collect()
}

type Point = (i32, i32);

/// The outlines of a mask, holes too, each a closed line along the points' own edges.
fn outlines(mask: &[bool], side: usize) -> Vec<Vec<Point>> {
    let n = i32::try_from(side).unwrap();
    let on = |x: i32, y: i32| x >= 0 && y >= 0 && x < n && y < n && mask[usize::try_from(y * n + x).unwrap()];
    let mut next: HashMap<Point, Vec<Point>> = HashMap::new();
    let mut starts = Vec::new();
    for y in 0..n {
        for x in 0..n {
            if !on(x, y) {
                continue;
            }
            for (empty, a, b) in [
                (!on(x, y - 1), (x, y), (x + 1, y)),
                (!on(x + 1, y), (x + 1, y), (x + 1, y + 1)),
                (!on(x, y + 1), (x + 1, y + 1), (x, y + 1)),
                (!on(x - 1, y), (x, y + 1), (x, y)),
            ] {
                if empty {
                    next.entry(a).or_default().push(b);
                    starts.push(a);
                }
            }
        }
    }
    let mut lines = Vec::new();
    for start in starts {
        let mut line = Vec::new();
        let mut at = start;
        while let Some(to) = next.get_mut(&at).and_then(Vec::pop) {
            line.push(at);
            at = to;
        }
        if line.len() > 2 {
            lines.push(line);
        }
    }
    lines
}

fn area(line: &[Point]) -> f64 {
    let twice: i32 = line.iter().zip(line.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    f64::from(twice).abs() / 2.0
}

/// A line with every point left out that is less than `slack` from the straight one: cut with a knife,
/// not traced.
fn straightened(line: &[Point], slack: f64) -> Vec<Point> {
    fn between(line: &[Point], slack: f64, out: &mut Vec<Point>) {
        let (a, b) = (line[0], line[line.len() - 1]);
        let (dx, dy) = (f64::from(b.0 - a.0), f64::from(b.1 - a.1));
        let long = dx.hypot(dy).max(1e-9);
        let off = |p: &Point| (dx * f64::from(p.1 - a.1) - dy * f64::from(p.0 - a.0)).abs() / long;
        let far = (1..line.len() - 1).max_by(|i, j| off(&line[*i]).total_cmp(&off(&line[*j])));
        if let Some(i) = far.filter(|i| off(&line[*i]) > slack) {
            between(&line[..=i], slack, out);
            between(&line[i..], slack, out);
        } else {
            out.push(a);
        }
    }
    let from = line[0];
    let apart = |p: &Point| (p.0 - from.0).pow(2) + (p.1 - from.1).pow(2);
    let half = (0..line.len()).max_by_key(|i| apart(&line[*i])).unwrap();
    let mut out = Vec::new();
    between(&line[..=half], slack, &mut out);
    let back: Vec<Point> = line[half..].iter().copied().chain([from]).collect();
    between(&back, slack, &mut out);
    out
}

/// A mask as an SVG path in a square of 100.
#[allow(clippy::cast_precision_loss)]
fn path(mask: &[bool], side: usize, slack: f64, least: f64) -> String {
    let scale = side as f64 / 512.0;
    let mut out = String::new();
    for line in outlines(mask, side) {
        if area(&line) < least * scale * scale {
            continue;
        }
        let cut = straightened(&line, slack * scale);
        if cut.len() < 3 {
            continue;
        }
        let part = |v: i32| {
            let v = format!("{:.1}", f64::from(v) * 100.0 / side as f64);
            v.strip_suffix(".0").map_or(v.clone(), str::to_string)
        };
        let points: Vec<String> = cut.iter().map(|(x, y)| format!("{} {}", part(*x), part(*y))).collect();
        out.push_str(&format!("M{}Z", points.join("L")));
    }
    out
}

/// The shapes of an object's colours: the whole of it in `a`, what is over that in `b` and `l`.
fn shapes(what: Picture, photo: &Photo) -> serde_json::Value {
    let side = photo.side;
    let whole = grown(&photo.of.iter().map(|of| *of > 0).collect::<Vec<_>>(), side, 2);
    let mut cut = serde_json::json!({ "a": path(&whole, side, 2.6, 60.0) });
    for ink in *b"bl" {
        let mine: Vec<bool> =
            photo.of.iter().map(|of| *of > 0 && cut_to(what).get(usize::from(*of) - 1) == Some(&ink)).collect();
        if mine.iter().any(|m| *m) {
            let closed = shrunk(&grown(&grown(&mine, side, 2), side, 3), side, 3);
            cut[char::from(ink).to_string()] = path(&closed, side, 2.2, 200.0).into();
        }
    }
    cut
}

// ------------------------------------------------------------------------------- the file

/// What the file holds: the pictures' names and shapes on its first line, then each grey picture, half
/// a byte a point.
fn unpacked() -> (serde_json::Value, Vec<u8>) {
    let mut all = Vec::new();
    flate2::read::DeflateDecoder::new(std::fs::File::open(FILE).unwrap()).read_to_end(&mut all).unwrap();
    let end = all.iter().position(|b| *b == b'\n').unwrap();
    (serde_json::from_slice(&all[..end]).unwrap(), all[end + 1..].to_vec())
}

fn each<T: Send>(draw: impl Fn(Picture) -> T + Sync) -> Vec<T> {
    let at_once = std::thread::available_parallelism().map_or(2, usize::from);
    let mut out = Vec::new();
    for some in Picture::ALL.chunks(at_once) {
        out.extend(std::thread::scope(|s| {
            let running: Vec<_> = some.iter().map(|p| s.spawn(|| draw(*p))).collect();
            running.into_iter().map(|r| r.join().unwrap()).collect::<Vec<_>>()
        }));
    }
    out
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_again() {
    let drawn = each(|what| {
        let photo = photograph(what, 4 * SIDE, 2, framing(what, 256));
        (smaller(&darkness(&photo), photo.side, SIDE), shapes(what, &photo))
    });
    let names: Vec<&str> = Picture::ALL.iter().map(|p| p.name()).collect();
    let cut: Vec<&serde_json::Value> = drawn.iter().map(|(_, c)| c).collect();
    let mut all = serde_json::json!({ "side": SIDE, "names": names, "cut": cut }).to_string().into_bytes();
    all.push(b'\n');
    for (dark, _) in &drawn {
        let half = |d: f32| (d * 15.0).round() as u8;
        all.extend(dark.chunks(2).map(|two| half(two[0]) << 4 | half(two[1])));
    }
    let mut out = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    out.write_all(&all).unwrap();
    std::fs::write(FILE, out.finish().unwrap()).unwrap();
}

#[test]
fn the_pictures_are_drawn_from_their_shapes() {
    if std::env::var_os("MOI_UPDATE_GOLDEN").is_some() {
        draw_again();
    }
    let (head, grey) = unpacked();
    let names: Vec<&str> = head["names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
    assert_eq!(names, Picture::ALL.iter().map(|p| p.name()).collect::<Vec<_>>());
    assert_eq!(grey.len(), Picture::ALL.len() * SIDE * SIDE / 2);
    let small = each(|what| smaller(&darkness(&photograph(what, 64, 1, framing(what, 64))), 64, 16));
    for (i, (what, now)) in Picture::ALL.iter().zip(small).enumerate() {
        let kept: Vec<f32> = grey[i * SIDE * SIDE / 2..(i + 1) * SIDE * SIDE / 2]
            .iter()
            .flat_map(|b| [f32::from(b >> 4) / 15.0, f32::from(b & 15) / 15.0])
            .collect();
        let kept = smaller(&kept, SIDE, 16);
        let apart = kept.iter().zip(&now).map(|(a, b)| (a - b).abs()).sum::<f32>() / 256.0;
        assert!(apart < 0.06, "{} is not what the file shows any more ({apart:.3} apart): draw it again", what.name());
        assert!(head["cut"][i]["a"].as_str().unwrap().starts_with('M'), "{} has no shape", what.name());
    }
}

#[test]
fn all_the_pictures_together_are_small() {
    let size = std::fs::metadata(FILE).unwrap().len();
    assert!(size < 40 * 1024, "{size} bytes");
}
