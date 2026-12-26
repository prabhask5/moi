/* Approved and Denied: a rubber stamp comes down and leaves its print, pink ink and dots for a yes,
   only dots for a no. ARCHITECTURE.md § The app (Motion). */
import { INK, clamp, draw, grid, night, out, part, radius, stampFoot } from "./dots.js";
import { $, calm, mv, run, stop } from "./moves.js";

/** The print a stamp leaves, as HTML: the word, a line under it, yes or no; `small` in the chat. */
export const stamp = (word, line, yes, small = false) => {
  const w = small ? (yes ? 136 : 104) : yes ? 292 : 238, h = small ? 42 : 106;
  return `<canvas class="stamp${small ? " s" : ""}" role="img" aria-label="${word}${line ? `, ${line}` : ""}" style="width:${w}px;height:${h}px" data-s='${JSON.stringify({ word, line, yes, small, w, h })}'></canvas>`;
};
const SERIF = 'ui-serif,"New York","Newsreader",Georgia,serif', SANS = '-apple-system,BlinkMacSystemFont,"SF Pro Text",Inter,system-ui,sans-serif';
const chance = (a, b) => {
  const v = Math.sin(a * 12.9898 + b * 78.233) * 43758.5453;
  return v - Math.floor(v);
};
const spaced = (x, text, w, y, gap, each) => {
  const widths = [...text].map((c) => x.measureText(c).width);
  let at = (w - widths.reduce((p, q) => p + q, 0) - gap * (widths.length - 1)) / 2;
  [...text].forEach((c, i) => {
    each(c, at, y);
    at += widths[i] + gap;
  });
};
const plates = new WeakMap();
/** What of a stamp takes ink, the frame and the word, and where its dots stand. */
const plate = (cv, o, dpr) => {
  const kept = plates.get(cv);
  if (kept) return kept;
  const m = document.createElement("canvas"), { w, h, small } = o;
  m.width = w * dpr;
  m.height = h * dpr;
  const y = m.getContext("2d", { willReadFrequently: true }), edge = small ? 4 : 7, size = small ? 18 : 37, pitch = small ? 2.1 : 2.9;
  y.scale(dpr, dpr);
  y.lineWidth = small ? 3.6 : 6.5;
  y.beginPath();
  y.roundRect(edge, edge, w - 2 * edge, h - 2 * edge, small ? 5 : 9);
  y.stroke();
  y.font = `800 ${size}px ${SERIF}`;
  y.lineWidth = small ? 0.5 : 1;
  y.lineJoin = "round";
  spaced(y, o.word, w, o.line ? h * 0.585 : h / 2 + size * 0.345, small ? 1.6 : 3.4, (c, a, b) => {
    y.fillText(c, a, b);
    y.strokeText(c, a, b);
  });
  const bits = y.getImageData(0, 0, m.width, m.height), dots = [], q = pitch * 0.32, g = grid(w, h, pitch);
  const inked = (u, v) => {
    const i = Math.round(u * dpr), j = Math.round(v * dpr);
    return i < 0 || j < 0 || i >= bits.width || j >= bits.height ? 0 : bits.data[(j * bits.width + i) * 4 + 3] / 255;
  };
  for (let i = 0; i < g.length; i += 2) {
    const u = g[i], v = g[i + 1], k = (inked(u, v) * 2 + inked(u - q, v) + inked(u + q, v) + inked(u, v - q) + inked(u, v + q)) / 6;
    if (k > 0.12) dots.push([u, v, k, (u / w) * 0.55 + (v / h) * 0.45, chance(u, v)]);
  }
  const made = { m, dots, pitch };
  plates.set(cv, made);
  return made;
};
/** Draw a stamp's print; `wet` while its ink still spreads, nothing while the stamp has not come down. */
export const imprint = (cv, { wet = 0, show = true } = {}) => {
  const o = JSON.parse(cv.dataset.s), { w, h } = o, dpr = Math.max(2, Math.min(3, devicePixelRatio || 1)), x = cv.getContext("2d");
  const P = INK[night() ? "night" : "day"], ink = getComputedStyle(cv).getPropertyValue("--ink").trim() || P.blue;
  if (cv.width !== w * dpr) {
    cv.width = w * dpr;
    cv.height = h * dpr;
  }
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  x.globalCompositeOperation = "source-over";
  x.clearRect(0, 0, w, h);
  if (!show) return;
  const { m, dots, pitch } = plate(cv, o, dpr), off = 1 + 3.5 * wet;
  if (o.yes) {
    x.save();
    x.translate(off * 1.5, off * 1.1);
    x.drawImage(m, 0, 0, w, h);
    x.globalCompositeOperation = "source-in";
    x.fillStyle = P.pink;
    x.fillRect(-9, -9, w + 18, h + 18);
    x.restore();
    x.save();
    x.globalCompositeOperation = "destination-out";
    x.beginPath();
    for (const [u, v, k, , r] of dots) {
      if (r >= 0.1 * (1 - wet) || k <= 0.8) continue;
      x.moveTo(u + pitch * 0.36, v);
      x.arc(u, v, pitch * 0.36, 0, 7);
    }
    x.fill();
    x.restore();
  }
  x.fillStyle = ink;
  x.beginPath();
  for (const [u, v, k, s, r] of dots) {
    const d = o.yes ? k * (0.1 + 0.86 * s) : k * (0.6 + 0.34 * s) * (r < 0.05 ? 0.4 : 1), R = Math.min(pitch * 0.72, radius(d, pitch) * (1 + 0.45 * wet));
    if (R <= 0.16) continue;
    x.moveTo(u + R, v);
    x.arc(u, v, R, 0, 7);
  }
  x.fill();
  if (!o.line) return;
  x.font = `600 10px ${SANS}`;
  spaced(x, o.line, w, h * 0.795, 2.4, (c, a, b) => x.fillText(c, a, b));
};
const FALL = 400, PRESS = 500, LIFT = 640, GONE = 1120, DRY = 1500;
/** The shadow under it, in dots, gathers as it comes. */
const shadow = (x, cx, cy, w, up) => {
  const rx = w * (0.52 + 0.25 * up), ry = rx * 0.42, sx = cx + 34 * up, sy = cy + 26 * up + 8, k = 1 - up / 0.8;
  x.fillStyle = night() ? "rgba(0,0,0,.7)" : "rgba(43,58,143,.5)";
  x.beginPath();
  for (let j = Math.floor((sy - ry) / 2.5); j * 2.5 < sy + ry; j++) {
    for (let i = Math.floor((sx - rx) / 2.5); i * 2.5 < sx + rx; i++) {
      if ((i + j) & 1) continue;
      const u = i * 2.5, v = j * 2.5, q = 1 - Math.hypot((u - sx) / rx, (v - sy) / ry), r = 2.6 * Math.min(1, q * 1.8) * k;
      if (q <= 0 || r <= 0.2) continue;
      x.moveTo(u + r, v);
      x.arc(u, v, r, 0, 7);
    }
  }
  x.fill();
};
/** The stamp falls over `host`, presses and lifts off; the ink is wet for a moment and then dries. */
export const stamps = (cv, host, delay = 0, lands) => {
  const foot = stampFoot();
  if (!cv) return;
  if (calm() || !foot) {
    imprint(cv);
    return lands?.();
  }
  $(".stamper", host)?.remove();
  imprint(cv, { show: false });
  const o = JSON.parse(cv.dataset.s), over = document.createElement("canvas"), dpr = Math.min(2, devicePixelRatio || 1);
  over.className = "stamper";
  host.append(over);
  const S = (o.w / foot[2]) * 1.17, tool = document.createElement("canvas");
  tool.fixed = Math.round(S);
  draw(tool, { n: "stamp", v: o.yes ? "yes" : "no", cell: o.small ? 2.6 : 3.8, fit: 1 });
  let down = false;
  run(over, 1, delay, (ms) => {
    if (!cv.isConnected) {
      stop(over);
      return over.remove();
    }
    const W = host.clientWidth, H = host.clientHeight, x = over.getContext("2d");
    if (over.width !== Math.round(W * dpr)) {
      over.width = Math.round(W * dpr);
      over.height = Math.round(H * dpr);
    }
    x.setTransform(dpr, 0, 0, dpr, 0, 0);
    x.clearRect(0, 0, W, H);
    if (ms <= 0) return;
    const page = host.getBoundingClientRect(), b = cv.getBoundingClientRect(), cx = b.left + b.width / 2 - page.left, cy = b.top + b.height / 2 - page.top;
    if (ms >= FALL && !down) {
      down = true;
      lands?.();
      mv(cv.closest(".body") || cv.parentElement, [{ transform: "none" }, { transform: `translateY(${o.small ? 2 : 5}px)`, offset: 0.35 }, { transform: "none" }], 190, 0, "ease-out");
    }
    if (down) imprint(cv, { wet: 1 - out(part(ms, LIFT, DRY)) });
    if (ms >= DRY) {
      stop(over);
      over.remove();
      return imprint(cv);
    }
    if (ms >= GONE) return;
    const up = ms < FALL ? 1 - Math.pow(part(ms, 0, FALL), 2) : Math.pow(part(ms, LIFT, GONE), 2.2);
    const pressed = ms < FALL || ms >= PRESS ? 0 : Math.sin(Math.PI * clamp((ms - FALL) / (PRESS - FALL)));
    if (up > 0.002 && up < 0.8) shadow(x, cx, cy, o.w, up);
    x.save();
    x.translate(cx + 16 * up, cy - (cy + S * 0.35) * up - 1);
    x.rotate((ms < FALL ? 0.2 : -0.16) * up - 0.03);
    x.scale(1 + 0.05 * pressed + 0.06 * up, 1 - 0.09 * pressed + 0.06 * up);
    x.drawImage(tool, -foot[0] * S, -foot[1] * S, S, S);
    x.restore();
  }, null, true);
};
