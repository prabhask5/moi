/* The prints: everyday objects in Ben-Day dots over flat, cut colours, each drawn on its own canvas
   and only while it moves. ARCHITECTURE.md § The connector (The look, Motion).
   A canvas says what it shows: data-n the picture, data-v its inks, data-thin the dots gone (in
   hundredths), data-slip set where the inks have slipped, data-pk what tells it from its neighbours. */
const INK = {
  day: { paper: "#F5F0E6", white: "#FBF8F1", sky: "#D5D8EC", soft: "#8FA0EA", pink: "#FF7EB6", rose: "#FDC2D9", dots: "#2B3A8F", blue: "#2B3A8F", bare: "#FBF8F1" },
  night: { paper: "#17181F", white: "#E6E3F4", sky: "#2C3052", soft: "#7E8FE8", pink: "#FF8CC0", rose: "#A8587F", dots: "#17181F", blue: "#17181F", bare: "#22243A" },
};
// a set of inks: the ground, the main colour, the second, the light one, and the dots of a ground that has them
const SETS = {
  a: ["sky", "pink", "soft", "white"], b: ["pink", "soft", "rose", "white"], c: ["soft", "pink", "sky", "white"],
  d: ["rose", "soft", "pink", "white"], e: ["bare", "soft", "pink", "rose", "pink"], f: ["bare", "pink", "soft", "sky", "soft"],
  g: ["blue", "pink", "soft", "white"], h: ["sky", "soft", "pink", "white", "soft"],
  pa: ["sky", "white", "white", "white"], pb: ["rose", "white", "white", "white"], pc: ["soft", "white", "white", "white"],
  pd: ["bare", "white", "white", "white", "soft"], ghost: [null, "faint", "faint", "faint"],
};
const NEXT = ["a", "b", "c", "d", "g", "e", "h", "f"];
const REGISTER = [1.6, 1.2];
const SLIPPED = [22, 13];

const still = matchMedia("(prefers-reduced-motion: reduce)");
const dusk = matchMedia("(prefers-color-scheme: dark)");
const night = () => {
  const c = document.documentElement.classList;
  return c.contains("dark") || (dusk.matches && !c.contains("light"));
};
const clamp = (x) => (x < 0 ? 0 : x > 1 ? 1 : x);
const lerp = (a, b, t) => a + (b - a) * t;
const part = (t, a, b) => clamp((t - a) / (b - a));
const out = (t) => 1 - Math.pow(1 - clamp(t), 3);
const both = (t) => ((t = clamp(t)), t < 0.5 ? 4 * t * t * t : 1 - Math.pow(2 - 2 * t, 3) / 2);
const mix = (a, b, t) => (t <= 0 ? a : t >= 1 ? b : `#${[1, 3, 5].map((i) => Math.round(lerp(parseInt(a.slice(i, i + 2), 16), parseInt(b.slice(i, i + 2), 16), t)).toString(16).padStart(2, "0")).join("")}`);

// ------------------------------------------------------------------ the pictures
const GREY = {};
const CUT = {};
let SIDE = 0;
let loading = null;
/** The pictures, from the bytes of prints.bin; every print on the page is drawn once they are here. */
const load = (bytes) =>
  (loading ??= bytes.then(async (b) => {
    const all = new Uint8Array(await new Response(new Blob([b]).stream().pipeThrough(new DecompressionStream("deflate-raw"))).arrayBuffer());
    const end = all.indexOf(10);
    const head = JSON.parse(new TextDecoder().decode(all.subarray(0, end)));
    SIDE = head.side;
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
const dark = (name, x, y) => {
  const f = GREY[name];
  if (!f || x < 0 || y < 0 || x > 1 || y > 1) return 0;
  const u = Math.min(SIDE - 1.001, Math.max(0, x * SIDE - 0.5));
  const v = Math.min(SIDE - 1.001, Math.max(0, y * SIDE - 0.5));
  const a = u | 0, b = v | 0, p = u - a, q = v - b, o = b * SIDE + a;
  return (f[o] * (1 - p) + f[o + 1] * p) * (1 - q) + (f[o + SIDE] * (1 - p) + f[o + SIDE + 1] * p) * q;
};
// how large a dot is where the picture is this dark
const radius = (d, pitch) => (d < 0.05 ? 0 : d > 0.93 ? 0.76 * pitch : pitch * (0.12 + 0.6 * Math.pow(d, 0.85)));
const grids = new Map();
const grid = (w, h, pitch) => {
  const key = `${w},${h},${pitch}`;
  let g = grids.get(key);
  if (!g) {
    const s = pitch * Math.SQRT1_2;
    g = [];
    for (let j = -1; j * s < h + pitch; j++) for (let i = -1; i * s < w + pitch; i++) if (!((i + j) & 1)) g.push(i * s, j * s);
    g = new Float32Array(g);
    if (grids.size > 40) grids.clear();
    grids.set(key, g);
  }
  return g;
};

// The dots of a print are set pixel by pixel and laid over its colours in one go: as a path, thousands
// of circles are slow, and differently so in every browser.
let sheet = null, bits = null, ink32 = null;
const pane = (w, h, hex) => {
  sheet ??= document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  if (!bits || bits.width !== w || bits.height !== h) {
    if (sheet.canvas.width < w) sheet.canvas.width = w;
    if (sheet.canvas.height < h) sheet.canvas.height = h;
    bits = sheet.createImageData(w, h);
    ink32 = new Uint32Array(bits.data.buffer);
  } else ink32.fill(0);
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)), bgr = (b << 16) | (g << 8) | r;
  const dot = (cx, cy, R) => {
    const far = R + 0.5, near = R > 0.5 ? (R - 0.5) * (R - 0.5) : 0;
    const x0 = Math.max(0, Math.floor(cx - far)), x1 = Math.min(w - 1, Math.floor(cx + far)), y1 = Math.min(h - 1, Math.floor(cy + far));
    for (let y = Math.max(0, Math.floor(cy - far)); y <= y1; y++) {
      const dy = y + 0.5 - cy, dy2 = dy * dy;
      for (let x = x0, k = y * w + x0; x <= x1; x++, k++) {
        const dx = x + 0.5 - cx, d2 = dx * dx + dy2;
        if (d2 >= far * far) continue;
        const a = d2 <= near ? 255 : ((far - Math.sqrt(d2)) * 255 * Math.min(1, 2 * R)) | 0;
        if (a > ink32[k] >>> 24) ink32[k] = ((a << 24) | bgr) >>> 0;
      }
    }
  };
  dot.over = (x) => {
    sheet.putImageData(bits, 0, 0);
    x.save();
    x.resetTransform();
    x.drawImage(sheet.canvas, 0, 0, w, h, 0, 0, w, h);
    x.restore();
  };
  return dot;
};

// ------------------------------------------------------------------ one print
const sizes = new WeakMap();
// a canvas whose place grew or shrank is drawn again at its new size
const resized = new ResizeObserver((seen) => {
  for (const { target: cv } of seen) {
    const size = sizes.get(cv);
    if (size && size.w === cv.clientWidth && size.h === cv.clientHeight) continue;
    sizes.delete(cv);
    if (!moving.has(cv)) rest(cv);
  }
});
/** What a canvas shows, as it rests. */
const rests = (cv) => ({ n: cv.dataset.n, v: cv.dataset.v, thin: (cv.dataset.thin || 0) / 100, off: cv.dataset.slip === undefined ? null : SLIPPED, t: 0 });
/**
 * Draw one print. Of `o`: n the picture and v its inks; n2 and v2 what it turns into and m how far;
 * dev how far its dots have developed; pull how far the ground, the colours and the dots are down;
 * off how far the colours are out of register; from where a wave starts, puff how far a swell has
 * gone; thin and gone the dots going; keep to draw over what is there.
 */
const draw = (cv, o) => {
  let size = sizes.get(cv);
  // two pixels to a point are enough while it moves; at rest it gets all the screen has
  const dpr = Math.max(1, Math.min(moving.has(cv) ? 2 : 3, devicePixelRatio || 1));
  if (!size || size.dpr !== dpr) {
    const w = cv.clientWidth, h = cv.clientHeight;
    resized.observe(cv);
    if (!w || !h) return;
    cv.width = Math.round(w * dpr);
    cv.height = Math.round(h * dpr);
    sizes.set(cv, (size = { w, h, dpr }));
  }
  const { w, h } = size;
  const x = cv.getContext("2d");
  const P = INK[night() ? "night" : "day"];
  const least = Math.min(w, h), small = least < 60;
  const pitch = small ? 1.75 : 1.1 + 0.0165 * least;
  const S = least * (h > w * 1.2 ? 1 : 0.97), X = (w - S) / 2, Y = (h - S) / 2;
  const m = clamp(o.m || 0), dev = o.dev ?? 1, pull = o.pull || [1, 1, 1];
  const off = o.off || (small ? [1, 0.8] : REGISTER);
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  if (!o.keep) x.clearRect(0, 0, w, h);
  const colour = (set, i) => (set[i] === "faint" ? (P === INK.night ? "#8488B0" : null) : set[i] && P[set[i]]);
  const inside = (p, paint) => {
    if (p <= 0) return;
    x.save();
    if (p < 1) {
      const y = h * p * 1.12;
      x.beginPath();
      x.moveTo(0, 0);
      x.lineTo(w, 0);
      x.lineTo(w, y - h * 0.12);
      x.lineTo(0, y);
      x.clip();
    }
    paint();
    x.restore();
  };
  const ground = (v, alpha) => {
    const set = SETS[v] || SETS.a, base = colour(set, 0);
    if (!base || alpha <= 0) return;
    x.globalAlpha = alpha;
    x.fillStyle = base;
    x.fillRect(0, 0, w, h);
    if (set[4]) {
      const g = grid(w, h, pitch * 1.5), dot = pane(cv.width, cv.height, P[set[4]]);
      x.globalAlpha = alpha * (P === INK.night ? 0.45 : 0.8);
      for (let i = 0; i < g.length; i += 2) dot(g[i] * dpr, g[i + 1] * dpr, pitch * 0.4 * dpr);
      dot.over(x);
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
    ["a", "b", "l"].forEach((ink, i) => {
      const c = colour(set, i + 1);
      if (!shapes[ink] || !c) return;
      x.fillStyle = c;
      x.fill(shapes[ink], "evenodd");
    });
    x.restore();
  };
  inside(pull[0], () => {
    ground(o.v, o.n2 && !colour(SETS[o.v2] || SETS.a, 0) ? 1 - both(m) : 1);
    if (o.n2) ground(o.v2, both(m));
  });
  inside(pull[1], () => {
    cut(o.n, o.v, o.n2 ? 1 - both(m * 1.6) : 1);
    if (o.n2) cut(o.n2, o.v2, both(m * 1.6 - 0.6));
  });
  inside(pull[2], () => {
    const g = grid(w, h, pitch), from = o.from || [0, 0], reach = Math.hypot(w, h);
    const dot = pane(cv.width, cv.height, mix(P.soft, P.dots, part(dev, 0.25, 0.7)));
    for (let i = 0; i < g.length; i += 2) {
      const gx = g[i], gy = g[i + 1], u = (gx - X) / S, v = (gy - Y) / S;
      const far = Math.hypot(gx - from[0] * w, gy - from[1] * h) / reach;
      let r = radius(dark(o.n, u, v), pitch);
      if (o.n2) {
        const e = both(m * 1.55 - far * 0.55);
        r = lerp(r, radius(dark(o.n2, u, v), pitch), e) * (1 - 0.35 * Math.sin(Math.PI * e));
      }
      if (dev < 1) r = lerp(pitch * (0.27 + 0.07 * Math.sin((gx + gy) / 26 - o.t / 260)), r, both(dev * 1.6 - far * 0.6));
      if (o.puff !== undefined) {
        const q = far * 1.25 - o.puff * 1.5 + 0.15;
        r *= 1 + 0.55 * Math.exp(-q * q * 90);
      }
      if (o.gone) r *= 1 - both(o.gone * 1.6 - far * 0.6);
      if (o.thin) r *= 1 - o.thin;
      if (r > 0.18) dot(gx * dpr, gy * dpr, r * dpr);
    }
    dot.over(x);
  });
  if (o.edges) {
    // the squeegee, where each ink is on its way down
    x.fillStyle = P === INK.night ? "rgba(230,227,244,.75)" : "rgba(43,58,143,.75)";
    for (const p of o.edges) {
      if (p < 0.01 || p > 0.99) continue;
      const y = h * p * 1.12;
      x.beginPath();
      x.moveTo(0, y);
      x.lineTo(w, y - h * 0.12);
      x.lineTo(w, y - h * 0.12 + 3);
      x.lineTo(0, y + 3);
      x.fill();
    }
  }
};
const rest = (cv) => draw(cv, rests(cv));

// ------------------------------------------------------------------ moving
const moving = new Map();
let frame = 0;
const tick = (now) => {
  frame = 0;
  for (const [cv, a] of moving) {
    if (!cv.isConnected) {
      moving.delete(cv);
      continue;
    }
    const ran = now - a.t0 - a.delay, t = a.forever ? Math.max(0, ran) : clamp(ran / a.for);
    a.paint(t);
    if (!a.forever && t >= 1) {
      moving.delete(cv);
      a.end?.();
    }
  }
  if (moving.size) frame = requestAnimationFrame(tick);
};
/** Paint a print from t = 0 to 1; the last movement given to a print is the one that runs. */
const move = (cv, ms, delay, paint, end, forever) => {
  if (still.matches) {
    moving.delete(cv);
    paint(forever ? 0 : 1);
    if (!forever) end?.();
    return;
  }
  moving.set(cv, { t0: performance.now(), for: ms, delay, paint, end, forever });
  paint(0);
  if (!frame) frame = requestAnimationFrame(tick);
};
const turnInto = (cv, to) => {
  for (const [k, v] of Object.entries(to)) {
    if (v === null) delete cv.dataset[k];
    else cv.dataset[k] = v;
  }
};

/** Waiting: an even screen of dots with a slow swell in it. */
const wait = (cv) => move(cv, 1, 0, (ms) => draw(cv, { ...rests(cv), v: "ghost", dev: 0, t: ms }), null, true);
/** The picture comes up out of the even dots; its colours are pulled down under it. */
const develop = (cv, delay = 0) => {
  const o = rests(cv);
  move(cv, 900, delay, (t) => draw(cv, { ...o, dev: part(t, 0, 0.9), t: performance.now() / 4, pull: [out(part(t, 0.05, 0.5)), out(part(t, 0.3, 0.85)), 1] }), () => rest(cv));
};
/** Other inks over the ones there: the ground, then the colours, which settle into register. */
const ink = (cv, v, delay = 0, ms = 620) => {
  const was = rests(cv);
  turnInto(cv, { v, thin: null });
  const is = rests(cv);
  move(cv, ms, delay, (t) => {
    const a = both(part(t, 0, 0.62)), b = both(part(t, 0.22, 0.86)), o = 1 - out(part(t, 0.5, 1));
    draw(cv, was);
    draw(cv, { ...is, keep: true, off: [REGISTER[0] + 7 * o, REGISTER[1] + 4 * o], pull: [a, b, 0] });
    draw(cv, { ...is, keep: true, pull: [0, 0, 1], edges: [a, b] });
  }, () => rest(cv));
};
/** One picture's dots become another's, from one side. */
const morph = (cv, from, delay = 0, side = 1) => {
  const is = rests(cv);
  move(cv, 760, delay, (t) => {
    const o = Math.sin(Math.PI * t);
    draw(cv, { n: from.n, v: from.v, n2: is.n, v2: is.v, m: t, t: 0, from: [side, 0.5], thin: lerp(from.thin || 0, is.thin, t), off: is.off || [REGISTER[0] + 5 * o, REGISTER[1] + 3 * o] });
  }, () => rest(cv));
};
/** Something needs the user: the inks shake out of register and come back, twice. */
const ring = (cv, delay = 0) => {
  const o = rests(cv);
  move(cv, 1900, delay, (t) => {
    const k = (t * 2) % 1, on = t < 1 ? (1 - k) ** 2 : 0;
    draw(cv, { ...o, off: [REGISTER[0] + 9 * on * Math.sin(k * 34), REGISTER[1] + 4 * on * Math.cos(k * 29)], from: [0.5, 0.55], puff: t < 1 ? k : undefined });
  }, () => rest(cv));
};
/** One swell through the dots. */
const puff = (cv, delay = 0, from = [-0.2, 0.5], ms = 700) => {
  const o = rests(cv);
  move(cv, ms, delay, (t) => draw(cv, { ...o, puff: t, from }), () => rest(cv));
};
/** Ended: the colour lifts off, the dots shrink away from where it was pressed. */
const gone = (cv, from = [0.5, 1]) =>
  new Promise((ended) => {
    const o = rests(cv);
    move(cv, 620, 0, (t) => draw(cv, { ...o, gone: t, from, pull: [1 - both(part(t, 0.2, 1)), 1 - both(part(t, 0, 0.7)), 1] }), ended);
  });
/** Not made: only the colour goes, and some of the dots. */
const lift = (cv, from, delay = 0) => {
  const is = rests(cv);
  move(cv, 700, delay, (t) => draw(cv, { ...is, v: from, thin: is.thin * both(t), pull: [1 - both(part(t, 0.15, 1)), 1 - both(part(t, 0, 0.75)), 1] }), () => rest(cv));
};
/** Not answering: the inks come almost together, and slide off again. */
const slip = (cv) => {
  const o = rests(cv);
  move(cv, 1, 0, (ms) => {
    const k = (ms % 3400) / 3400;
    const near = k < 0.35 ? both(k / 0.35) : k < 0.5 ? 1 - 0.3 * Math.sin(((k - 0.35) / 0.15) * Math.PI * 2) : 1 - both((k - 0.5) / 0.4);
    draw(cv, { ...o, off: [SLIPPED[0] - 17 * near, SLIPPED[1] - 10 * near] });
  }, null, true);
};
/** Answering again: the inks lock into register, and a swell goes out. */
const back = (cv) => {
  const was = rests(cv);
  turnInto(cv, { slip: null, thin: null });
  move(cv, 700, 0, (t) => {
    const q = out(t);
    draw(cv, { ...was, thin: was.thin * (1 - q), off: [lerp(SLIPPED[0], REGISTER[0], q), lerp(SLIPPED[1], REGISTER[1], q)], puff: t, from: [0.5, 0.4] });
  }, () => rest(cv));
};
/** Wrong: a shake of the head. */
const no = (cv, end) => {
  const o = rests(cv);
  move(cv, 520, 0, (t) => draw(cv, { ...o, off: [REGISTER[0] + 10 * (1 - t) * Math.sin(t * 32), REGISTER[1]] }), end);
};
/** A secret: what was typed is dots already; they gather into the envelope, and its colours close. */
const seal = (cv) => {
  const o = rests(cv);
  move(cv, 1500, 0, (t) => {
    draw(cv, { ...o, dev: both(part(t, 0, 0.6)), t: 0, pull: [out(part(t, 0.45, 0.8)), out(part(t, 0.6, 1)), 1] });
  }, () => rest(cv));
};
/** Touched: its inks change. */
const touch = (cv) => {
  const v = cv.dataset.v;
  if (v === "ghost" || v[0] === "p") puff(cv, 0, [0.5, 0.5]);
  else ink(cv, NEXT[(NEXT.indexOf(v) + 1) % NEXT.length]);
};

const all = (root = document) => [...root.querySelectorAll("canvas.pr")];
const large = (root = document) => all(root).filter((c) => !c.classList.contains("s"));
/** Draw every print under `root` that is not moving, as it rests. */
const settle = (root) => all(root).forEach((c) => moving.has(c) || rest(c));
dusk.addEventListener("change", () => settle());

window.moiPrints = { load, large, settle, rests, wait, develop, ink, morph, ring, puff, gone, lift, slip, back, no, seal, touch, turnInto, still, get moving() { return moving.size; } };
