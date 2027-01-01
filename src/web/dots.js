/* The prints: everyday objects in Ben-Day dots over flat, cut colours, each drawn on its own canvas
   and only while it moves. ARCHITECTURE.md § The app (The look).
   A canvas says what it shows in data-p: n the picture, v its inks, cell how far apart the dots stand,
   fit, cx and cy how it is framed, off how far the colours are out of register, thin the dots gone,
   pull how far the ground, the colours and the dots are down, wait set while only dots stand there, fell set
   where it lies on its side: what it stands for is down. */
export const INK = {
  day: { paper: "#F5F0E6", white: "#FBF8F1", sky: "#D5D8EC", soft: "#8FA0EA", pink: "#FF7EB6", rose: "#FDC2D9", blue: "#2B3A8F", bare: "#FBF8F1", dim: "#F5F0E6" },
  night: { paper: "#17181F", white: "#E6E3F4", sky: "#2C3052", soft: "#7E8FE8", pink: "#FF8CC0", rose: "#A8587F", blue: "#17181F", bare: "#22243A", dim: "#8488B0" },
};
// a set of inks: the ground, the main colour, the second, the light one, and the dots of a ground that has them
const SETS = {
  a: ["sky", "pink", "soft", "white"],
  b: ["pink", "soft", "rose", "white"],
  c: ["soft", "pink", "sky", "white"],
  d: ["rose", "soft", "pink", "white"],
  e: ["bare", "soft", "pink", "rose", "pink"],
  f: ["bare", "pink", "soft", "sky", "soft"],
  g: ["blue", "pink", "soft", "white"],
  h: ["sky", "soft", "pink", "white", "soft"],
  pa: ["sky", "white", "white", "white"],
  pb: ["rose", "white", "white", "white"],
  pc: ["soft", "white", "white", "white"],
  pd: ["bare", "white", "white", "white", "soft"],
  ghost: [null, "faint", "faint", "faint"],
  yes: [null, "pink", "soft", "rose"],
  no: [null, "dim", "dim", "dim"],
};
const REGISTER = [1.6, 1.2];

const dusk = matchMedia("(prefers-color-scheme: dark)");
/* An iPhone turns an app that is out of sight to light and back, for its pictures of it: what is drawn stays as it
   was until somebody looks again. */
let seen = dusk.matches;
const told = new Set();
const dusks = () => {
  if (document.hidden || seen === dusk.matches) return;
  seen = dusk.matches;
  told.forEach((then) => then());
};
dusk.addEventListener("change", dusks);
addEventListener("visibilitychange", dusks);
/** `then` whenever the device goes from day to night or back, until `signal`. */
export const atDusk = (then, signal) => {
  told.add(then);
  signal?.addEventListener("abort", () => told.delete(then));
};
/** Whether it is night: the device's setting, or the one chosen on this page. */
export const night = () => {
  const c = document.documentElement.classList;
  return c.contains("dark") || (seen && !c.contains("light"));
};
export const clamp = (x) => (x < 0 ? 0 : x > 1 ? 1 : x);
export const lerp = (a, b, t) => a + (b - a) * t;
export const part = (t, a, b) => clamp((t - a) / (b - a));
export const out = (t) => 1 - Math.pow(1 - clamp(t), 3);
export const both = (t) => ((t = clamp(t)), t < 0.5 ? 4 * t * t * t : 1 - Math.pow(2 - 2 * t, 3) / 2);
const mix = (a, b, t) =>
  t <= 0 ? a : t >= 1 ? b : `#${[1, 3, 5].map((i) => Math.round(lerp(parseInt(a.slice(i, i + 2), 16), parseInt(b.slice(i, i + 2), 16), t)).toString(16).padStart(2, "0")).join("")}`;

// ------------------------------------------------------------------ the pictures
const GREY = {};
const CUT = {};
let SIDE = 0;
let STAMP = null;
let loading = null;
/** The pictures, from pictures.bin: a line of JSON (the names, the shapes the colours are cut to, how
    the rubber stamp stands), then a grey picture of 4 bits a point for each. */
export const load = (address) =>
  (loading ??= fetch(address).then(async (r) => {
    const all = new Uint8Array(await new Response(r.body.pipeThrough(new DecompressionStream("deflate-raw"))).arrayBuffer());
    const end = all.indexOf(10);
    const head = JSON.parse(new TextDecoder().decode(all.subarray(0, end)));
    SIDE = head.side;
    STAMP = head.stamp;
    head.names.forEach((name, i) => {
      const from = end + 1 + (i * SIDE * SIDE) / 2;
      const grey = new Float32Array(SIDE * SIDE);
      for (let k = 0; k < grey.length; k += 2) {
        const two = all[from + k / 2];
        grey[k] = (two >> 4) / 15;
        grey[k + 1] = (two & 15) / 15;
      }
      GREY[name] = grey;
      CUT[name] = Object.fromEntries(Object.entries(head.cut[i]).map(([ink, d]) => [ink, new Path2D(d)]));
    });
  }));
/** Where the foot of the rubber stamp is in its picture: its middle, its bottom, its width. */
export const stampFoot = () => STAMP;
const dark = (name, x, y) => {
  const f = GREY[name];
  if (!f || x < 0 || y < 0 || x > 1 || y > 1) return 0;
  const u = Math.min(SIDE - 1.001, Math.max(0, x * SIDE - 0.5));
  const v = Math.min(SIDE - 1.001, Math.max(0, y * SIDE - 0.5));
  const a = u | 0, b = v | 0, p = u - a, q = v - b, o = b * SIDE + a;
  return (f[o] * (1 - p) + f[o + 1] * p) * (1 - q) + (f[o + SIDE] * (1 - p) + f[o + SIDE + 1] * p) * q;
};
/** What stands out of an object by itself, and where its lower edge is: the handset of the telephone. */
const HAND = { phone: 0.46 };
/** The rest goes on under it by so much: no gap opens where it is lifted. */
const UNDER = 0.06;
/** How what has fallen over lies. */
export const FELL = { y: 0.03, rz: -13 };
/** Where (u, v) of a picture was before the object was moved: `m` {x, y} in parts of the picture, rz in degrees, s. */
const before = (m, u, v) => {
  const a = (-(m.rz || 0) * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a), x = u - 0.5 - (m.x || 0), y = v - 0.5 - (m.y || 0), k = 1 / (m.s || 1);
  return [(x * c - y * s) * k + 0.5, (x * s + y * c) * k + 0.5];
};
/** How large a dot is where the picture is this dark. */
export const radius = (d, pitch) => (d < 0.05 ? 0 : d > 0.93 ? 0.76 * pitch : pitch * (0.12 + 0.6 * Math.pow(d, 0.85)));
const grids = new Map();
/** Where the dots stand: rows turned by 45 degrees. */
export const grid = (w, h, pitch) => {
  const key = `${w},${h},${pitch}`;
  let g = grids.get(key);
  if (!g) {
    const s = pitch * Math.SQRT1_2;
    g = [];
    for (let j = -1; j * s < h + pitch; j++) for (let i = -1; i * s < w + pitch; i++) if (!((i + j) & 1)) g.push(i * s, j * s);
    g = new Float32Array(g);
    if (grids.size > 60) grids.clear();
    grids.set(key, g);
  }
  return g;
};

// The dots are set pixel by pixel and laid over the colours in one go: as a path, thousands of circles
// are slow, and differently so in every browser.
// A sheet has the size of what is drawn on it: the browser copies all of one that was just laid down.
const sheets = new Map();
const sheetOf = (w, h) => {
  const key = `${w},${h}`;
  let s = sheets.get(key);
  if (s) s.ink32.fill(0);
  else {
    const c = document.createElement("canvas");
    c.width = w;
    c.height = h;
    const x = c.getContext("2d", { willReadFrequently: true }), bits = x.createImageData(w, h);
    s = { x, bits, ink32: new Uint32Array(bits.data.buffer) };
    if (sheets.size > 11) sheets.delete(sheets.keys().next().value);
    sheets.set(key, s);
  }
  return s;
};
/** A pane of dots in one ink: call it with the middle and the radius in pixels, then `over(context)`. `left` is
 * where it begins, for what is drawn again from there on. */
export const pane = (w, h, hex, left = 0) => {
  const { x: sheet, bits, ink32 } = sheetOf(w, h);
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)), bgr = (b << 16) | (g << 8) | r, line = w;
  const dot = (cx, cy, R) => {
    const far = R + 0.5, near = R > 0.5 ? (R - 0.5) * (R - 0.5) : 0;
    const x0 = Math.max(0, Math.floor(cx - far)), x1 = Math.min(w - 1, Math.floor(cx + far)), y1 = Math.min(h - 1, Math.floor(cy + far));
    for (let y = Math.max(0, Math.floor(cy - far)); y <= y1; y++) {
      const dy = y + 0.5 - cy, dy2 = dy * dy;
      for (let x = x0, k = y * line + x0; x <= x1; x++, k++) {
        const dx = x + 0.5 - cx, d2 = dx * dx + dy2;
        if (d2 >= far * far) continue;
        const a = d2 <= near ? 255 : ((far - Math.sqrt(d2)) * 255 * Math.min(1, 2 * R)) | 0;
        if (a > ink32[k] >>> 24) ink32[k] = ((a << 24) | bgr) >>> 0;
      }
    }
  };
  dot.over = (x) => {
    sheet.putImageData(bits, 0, 0);
    laid(x, sheet.canvas, left);
  };
  return dot;
};
const laid = (x, canvas, left = 0) => {
  x.save();
  x.resetTransform();
  x.drawImage(canvas, left, 0);
  x.restore();
};
const grounds = new Map();
/** The dots of a ground, which stand still: drawn once for each size and ink. */
const groundDots = (w, h, dpr, W, H, pitch, hex) => {
  const key = `${W},${H},${dpr},${pitch},${hex}`;
  let c = grounds.get(key);
  if (!c) {
    const g = grid(w, h, pitch * 1.5), dot = pane(W, H, hex);
    for (let i = 0; i < g.length; i += 2) dot(g[i] * dpr, g[i + 1] * dpr, pitch * 0.4 * dpr);
    c = document.createElement("canvas");
    c.width = W;
    c.height = H;
    dot.over(c.getContext("2d"));
    if (grounds.size > 23) grounds.delete(grounds.keys().next().value);
    grounds.set(key, c);
  }
  return c;
};

// ------------------------------------------------------------------ one print
const sizes = new WeakMap();
const waiting = { moving: () => false, again: () => {}, seen: true };
/** What draws a canvas again when its place grew, and whether it is moving (moves.js says both); and whether
 * anybody sees the page: for nobody nothing is drawn (the demo, on a jump). */
export const watch = (w) => Object.assign(waiting, w);
const resized = new ResizeObserver((seen) => {
  for (const { target: cv } of seen) {
    const size = sizes.get(cv);
    if (size && size.w === cv.clientWidth && size.h === cv.clientHeight) continue;
    sizes.delete(cv);
    if (!waiting.moving(cv)) waiting.again(cv);
  }
});
/** Once for each: Safari begins anew with one it is told of again, and then keeps its next change to itself. */
const observed = new WeakSet();
/** A canvas at its size on the page: its context, set to points, and its width, height and pixels to a point. */
export const fitted = (cv, most = 3) => {
  if (!waiting.seen) return null;
  let size = sizes.get(cv);
  const dpr = Math.max(1, Math.min(most, devicePixelRatio || 1));
  if (!size || size.dpr !== dpr || (cv.fixed?.length && (size.w !== cv.fixed[0] || size.h !== cv.fixed[1]))) {
    const [fw, fh] = [cv.fixed || 0].flat().concat(cv.fixed || 0), w = cv.clientWidth || fw, h = cv.clientHeight || fh;
    if (!cv.fixed && !observed.has(cv)) observed.add(cv) && resized.observe(cv);
    if (!w || !h) return null;
    cv.width = Math.round(w * dpr);
    cv.height = Math.round(h * dpr);
    sizes.set(cv, (size = { w, h, dpr }));
  }
  const x = cv.getContext("2d");
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { x, ...size };
};
/** What a canvas shows, as it rests. */
export const shows = (cv) => JSON.parse(cv.dataset.p);
/**
 * Draw one print: `o` is what it shows, and of a movement: n2 and v2 what it turns into and m how far;
 * dev how far its dots have developed; from where a wave starts, puff how far a swell has gone; gone the
 * dots going; at how the object stands, the screen of dots standing still, and hand how its handset does;
 * keep to draw over what is there; inked to give the dots their last ink at once.
 */
export const draw = (cv, o) => {
  // two pixels to a point are enough while it moves; at rest it gets all the screen has
  const at = fitted(cv, waiting.moving(cv) ? 2 : 3);
  if (!at) return;
  const { x, w, h, dpr } = at;
  const P = INK[night() ? "night" : "day"], isNight = P === INK.night;
  const pitch = o.cell || (Math.min(w, h) < 100 ? 2.6 : Math.min(w, h) < 150 ? 3.1 : 4);
  const S = Math.min(w, h) * (o.fit || 1), X = (o.cx ?? 0.5) * w - S / 2, Y = (o.cy ?? 0.5) * h - S / 2;
  const m = clamp(o.m || 0), dev = o.dev ?? 1, pull = o.pull || [1, 1, 1], off = o.off || REGISTER;
  if (!o.keep) x.clearRect(0, 0, w, h);
  const at_ = o.at || (o.fell && !o.wait ? FELL : null), hand = o.hand && HAND[o.n] ? o.hand : null;
  // the handset lies over the rest, and where it was there is nothing
  const seen = (u, v) => {
    if (at_) [u, v] = before(at_, u, v);
    if (!hand) return dark(o.n, u, v);
    const [a, b] = before(hand, u, v), up = b < HAND[o.n] ? dark(o.n, a, b) : 0;
    return Math.max(up, v >= HAND[o.n] - UNDER ? dark(o.n, u, v) : 0);
  };
  const colour = (set, i) => (set[i] === "faint" ? (isNight ? "#8488B0" : null) : set[i] && P[set[i]]);
  const inside = (p, paint) => {
    if (p <= 0) return;
    x.save();
    if (p < 1) {
      x.beginPath();
      x.moveTo(0, 0);
      x.lineTo(w, 0);
      x.lineTo(w, h * p * 1.12 - h * 0.12);
      x.lineTo(0, h * p * 1.12);
      x.clip();
    }
    paint();
    x.restore();
  };
  const ground = (v, alpha, dots) => {
    const set = SETS[v] || SETS.a, base = colour(set, 0);
    if (!base || alpha <= 0) return;
    x.globalAlpha = alpha;
    x.fillStyle = base;
    x.fillRect(0, 0, w, h);
    if (set[4] && dots) {
      x.globalAlpha = alpha * (isNight ? 0.55 : 0.8);
      laid(x, groundDots(w, h, dpr, cv.width, cv.height, pitch, P[set[4]]));
    }
    x.globalAlpha = 1;
  };
  const cut = (n, v, alpha) => {
    const shapes = CUT[n], set = SETS[v] || SETS.a;
    if (!shapes || alpha <= 0) return;
    x.save();
    x.globalAlpha = alpha;
    x.translate(X + off[0], Y + off[1]);
    x.scale(S / 100, S / 100);
    const stands = (m) => {
      x.translate(50 + 100 * (m.x || 0), 50 + 100 * (m.y || 0));
      x.rotate(((m.rz || 0) * Math.PI) / 180);
      x.scale(m.s || 1, m.s || 1);
      x.translate(-50, -50);
    };
    const inks = () =>
      ["a", "b", "l"].forEach((ink, i) => {
        const c = colour(set, i + 1);
        if (!shapes[ink] || !c) return;
        x.fillStyle = c;
        x.fill(shapes[ink], "evenodd");
      });
    if (at_) stands(at_);
    if (hand) {
      const edge = HAND[n] * 100;
      for (const [top, tall, m] of [[edge - 100 * UNDER, 200, null], [-100, 100 + edge, hand]]) {
        x.save();
        if (m) stands(m);
        x.beginPath();
        x.rect(-100, top, 300, tall);
        x.clip();
        inks();
        x.restore();
      }
    } else inks();
    x.restore();
  };
  inside(pull[0], () => {
    const leaves = o.n2 && !colour(SETS[o.v2] || SETS.a, 0);
    ground(o.v, leaves ? 1 - both(m) : 1, true);
    if (o.n2) ground(o.v2, both(m), true);
  });
  inside(pull[1], () => {
    cut(o.n, o.v, o.n2 ? 1 - both(m * 1.6) : 1);
    if (o.n2) cut(o.n2, o.v2, both(m * 1.6 - 0.6));
  });
  inside(pull[2], () => {
    const g = grid(w, h, pitch), from = o.from || [0, 0], reach = Math.hypot(w, h), fx = from[0] * w, fy = from[1] * h;
    // a wave: how far a dot is from where it starts
    const wave = o.n2 || dev < 1 || o.puff != null || o.gone;
    const dot = pane(cv.width, cv.height, o.inked ? P.blue : mix(P.soft, P.blue, part(dev, 0.25, 0.7)));
    for (let i = 0; i < g.length; i += 2) {
      const gx = g[i], gy = g[i + 1], u = (gx - X) / S, v = (gy - Y) / S;
      const far = wave ? Math.sqrt((gx - fx) * (gx - fx) + (gy - fy) * (gy - fy)) / reach : 0;
      let r = radius(at_ || hand ? seen(u, v) : dark(o.n, u, v), pitch);
      if (o.n2) {
        const e = both(m * 1.55 - far * 0.55);
        r = lerp(r, radius(dark(o.n2, u, v), pitch), e) * (1 - 0.35 * Math.sin(Math.PI * e));
      }
      if (dev < 1) r = lerp(pitch * (0.27 + 0.07 * Math.sin((gx + gy) / 26 - (o.t || 0) / 260)), r, both(dev * 1.6 - far * 0.6));
      if (o.puff != null) {
        const q = far * 1.25 - o.puff * 1.5 + 0.15;
        r *= 1 + 0.55 * Math.exp(-q * q * 90);
      }
      if (o.gone) r *= 1 - both(o.gone * 1.6 - far * 0.6);
      if (o.thin) r *= 1 - o.thin;
      if (r > 0.18) dot(gx * dpr, gy * dpr, r * dpr);
    }
    dot.over(x);
  });
  for (const p of o.edges || []) {
    // the squeegee, where each ink is on its way down
    if (p < 0.01 || p > 0.99) continue;
    const y = h * p * 1.12;
    x.fillStyle = isNight ? "rgba(230,227,244,.75)" : "rgba(43,58,143,.75)";
    x.beginPath();
    x.moveTo(0, y);
    x.lineTo(w, y - h * 0.12);
    x.lineTo(w, y - h * 0.12 + 3);
    x.lineTo(0, y + 3);
    x.fill();
  }
};
/** Draw a print as it rests; one that waits rests in even dots. */
export const rest = (cv) => {
  const o = shows(cv);
  draw(cv, o.wait ? { ...o, v: "ghost", dev: 0, t: 0 } : o);
};
const coming = new IntersectionObserver((seen) => {
  for (const { target: cv, isIntersecting } of seen) {
    if (!isIntersecting) continue;
    coming.unobserve(cv);
    if (cv.isConnected && !waiting.moving(cv)) rest(cv);
  }
}, { rootMargin: "300px" });
/** Draw prints as they rest: those on the screen now, the others when they are about to be on it. */
export const restAll = (all) => {
  const on = all.map((cv) => cv.getBoundingClientRect().top < innerHeight + 160);
  all.forEach((cv, i) => (on[i] ? rest(cv) : coming.observe(cv)));
};
/** Every print under `root`, at rest. */
export const prints = (root) => [...root.querySelectorAll("canvas[data-p]")];
dusk.addEventListener("change", () => prints(document).forEach((c) => waiting.moving(c) || rest(c)));
/** A print, as HTML: the picture, its inks, its height, how it is framed. It is as wide as its place unless `w` is given. */
export const print = (n, v, h, o = {}) => {
  const { w, key, ...p } = o;
  return `<canvas class="pr"${key ? ` data-k="${key}"` : ""} aria-hidden="true" style="${w ? `width:${w}px;` : ""}height:${h}px" data-p='${JSON.stringify({ n, v, ...p })}'></canvas>`;
};
