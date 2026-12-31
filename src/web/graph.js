/* A graph is a print too: its screen of dots stands still and the value moves through it. A dot is as
   big as the value is near. ARCHITECTURE.md § The app (The look, Motion). It draws only while something
   of it changes: a reading that came, another range, a finger on it. */
import { INK, both, clamp, fitted, grid, lerp, night, out, pane } from "./dots.js";
import { $, $$, SPRING, calm } from "./moves.js";

/** How many readings a graph shows, whatever its range. */
export const POINTS = 97;
const PITCH = 6.4;
/** The drawn value at `u` (0 the oldest, 1 now); null where nothing was read. */
const at = (ys, u) => {
  const q = clamp(u) * (POINTS - 1), i = Math.min(POINTS - 2, q | 0), a = ys[i], b = ys[i + 1];
  return a == null || b == null ? (q - i < 0.5 ? a : b) : lerp(a, b, q - i);
};
const paint = (cv, ys, o) => {
  const f = fitted(cv, 3);
  if (!f) return;
  const { x, w, h, dpr } = f, dark = night(), P = INK[dark ? "night" : "day"], cool = o.kind === "c", c = PITCH;
  // what stands still stays: only what is right of the first reading that moves is drawn again
  const left = o.since > 1 ? Math.max(0, Math.floor((((o.since - 1) / (POINTS - 1) - 1 / 160) * w - 2 * c) * dpr)) : 0;
  if (left) {
    x.save();
    x.beginPath();
    x.rect(left / dpr, 0, w, h);
    x.clip();
  }
  x.clearRect(left / dpr, 0, w, h);
  // the second ink under it, a little out of register
  const end = out((o.dev - 0.25) / 0.75);
  if (end > 0) {
    x.save();
    x.globalAlpha = dark ? 0.5 : 0.62;
    x.translate(2.6, 2.2);
    x.beginPath();
    x.moveTo(0, h);
    for (let i = 0; i <= 160; i++) {
      const u = (i / 160) * end;
      x.lineTo(u * w, h - (at(ys, u) ?? 0) * h);
    }
    x.lineTo(end * w, h);
    x.fillStyle = cool ? (dark ? P.soft : "#C5CEF6") : P.rose;
    x.fill();
    x.restore();
  }
  const g = grid(w, h, c), low = [], big = [];
  for (let i = 0; i < g.length; i += 2) {
    const gx = g[i];
    if ((gx + 2 * c) * dpr < left) continue;
    const gy = g[i + 1], u = gx / w, y = at(ys, u), top = h - (y ?? -1) * h, q = (gy - top) / Math.max(1, h - top);
    const on = y == null ? 0 : both(((gy - top) / c + 0.8) / 1.5), grown = out(o.dev * 1.7 - u * 0.7);
    let r = lerp(0.5, c * (0.62 - 0.4 * Math.pow(clamp(q), 0.7)), on);
    // nothing is there yet: a slow swell rolls through the even dots, as over the sea
    const sea = 0.5 + 0.5 * Math.sin(gx / 30 - o.t / 330 + 1.3 * Math.sin(gy / 34 + o.t / 900));
    r = lerp(c * (0.15 + 0.3 * sea * sea * (0.35 + (0.65 * gy) / h)), r, grown);
    if (o.puff != null) {
      const z = Math.abs(1 - u) * 1.2 - o.puff * 1.6 + 0.1;
      r *= 1 + 0.5 * Math.exp(-z * z * 60);
    }
    if (o.finger != null && Math.abs(gx - o.finger * w) < c * 0.6 && on > 0.5) r = Math.max(r, c * 0.5);
    (on > 0.5 && q < 0.16 + (3 * c) / h ? big : low).push(gx, gy, r);
  }
  for (const [dots, ink] of [[low, cool ? P.soft : P.pink], [big, dark ? P.white : P.blue]]) {
    const dot = pane(cv.width - left, cv.height, ink, left);
    for (let i = 0; i < dots.length; i += 3) dot(dots[i] * dpr - left, dots[i + 1] * dpr, dots[i + 2] * dpr);
    dot.over(x);
  }
  if (left) x.restore();
  return `${cv.width},${cv.height},${dark}`;
};

/** Only the digits that changed roll, up when it grew and down when it fell. */
export const roll = (el, text, up = true) => {
  if (!el || el.dataset.v === text) return;
  el.dataset.v = text;
  const digits = $$("i", el);
  if (digits.length !== text.length) {
    el.innerHTML = [...text].map((c) => `<i><b>${c}</b></i>`).join("");
    return;
  }
  [...text].forEach((c, k) => {
    const old = $$("b", digits[k]), was = old.pop();
    if (was.textContent === c) return;
    old.forEach((o) => o.remove());
    const is = document.createElement("b");
    is.textContent = c;
    digits[k].append(is);
    if (calm()) return was.remove();
    const from = up ? 100 : -100;
    is.animate([{ transform: `translateY(${from}%)` }, { transform: "none" }], { duration: 420, easing: SPRING, fill: "backwards" });
    was.animate([{ transform: "none" }, { transform: `translateY(${-from}%)` }], { duration: 420, easing: SPRING, fill: "forwards" }).onfinish = () => was.remove();
  });
};
/** A number whose digits can roll, as HTML. */
export const digits = (text) => `<span class="num" data-v="${text}">${[...text].map((c) => `<i><b>${c}</b></i>`).join("")}</span>`;

const NONE = Array(POINTS).fill(null);
const drawn = new Set();
let frame = 0;
const tick = (now) => {
  frame = 0;
  for (const g of drawn) {
    if (!g.el.isConnected) drawn.delete(g);
    else if (!g.step(now)) drawn.delete(g);
  }
  if (drawn.size) frame = requestAnimationFrame(tick);
};

/** One graph on a page: its number, its curve, and what it does when something happens. */
export class Graph {
  /** `el` the card, `metric` {kind: "a"|"c", max, digits after the point} */
  constructor(el, metric) {
    Object.assign(this, { el, ...metric, cv: $("canvas", el), num: $(".num", el), line: $(".finger", el), plot: $(".plot", el), ys: null, dev: 1, finger: null });
    const touch = (e) => {
      const b = this.plot.getBoundingClientRect();
      this.finger = clamp((e.clientX - b.left) / b.width);
      this.wake();
    };
    this.plot.addEventListener("pointermove", touch);
    this.plot.addEventListener("pointerdown", touch);
    this.plot.addEventListener("pointerleave", () => {
      this.finger = null;
      this.wake();
    });
  }
  wake() {
    if (calm()) return this.step(performance.now() + 1e6);
    drawn.add(this);
    if (!frame) frame = requestAnimationFrame(tick);
  }
  /** Its readings are on their way: the dots roll, and three dots stand for the number. */
  waits() {
    this.waiting = true;
    this.el.classList.add("waits");
    this.el.setAttribute("aria-busy", "true");
    this.wake();
  }
  arrived() {
    this.waiting = false;
    this.el.classList.remove("waits");
    this.el.removeAttribute("aria-busy");
  }
  /** The first readings: even dots, then each grows to its value, left to right. */
  comes(ys, delay = 0) {
    this.arrived();
    this.to = ys;
    this.from = null;
    this.born = performance.now() + delay;
    this.says(ys.at(-1));
    this.wake();
  }
  /** The curve as it is now, at rest: for a page that is drawn again. */
  stands(ys) {
    this.arrived();
    this.to = ys;
    this.from = null;
    this.born = null;
    this.step(performance.now() + 1e6);
  }
  /** A reading came: the curve moves one step through the still dots. A jump swells back through them. */
  reads(ys) {
    const jump = this.ys && Math.abs((ys.at(-1) ?? 0) - (this.to?.at(-1) ?? 0)) > 0.18;
    this.from = this.ys;
    this.to = ys;
    this.moved = performance.now();
    this.takes = jump ? 900 : 600;
    this.sweep = false;
    if (jump) this.swell = this.moved + 200;
    this.wake();
  }
  /** Another range: one curve turns into the other. */
  ranges(ys) {
    this.arrived();
    this.from = this.ys;
    this.to = ys;
    this.moved = performance.now();
    this.takes = 760;
    this.sweep = true;
    this.wake();
  }
  /** Its number: a dash where nothing could be read. */
  says(v) {
    // a small number says more in the smaller unit, or with a digit more
    const n = (v ?? 0) * this.max, less = this.less && n < this.less.under ? this.less : null, how = less || this;
    roll(this.num, v == null ? "–" : (n * (less ? less.times : 1)).toFixed(how.dec), (v ?? 0) >= (this.shown ?? 0));
    const unit = this.num.parentElement.querySelector("small");
    if (unit && unit.textContent !== how.unit) unit.textContent = how.unit;
    this.shown = v;
  }
  /** Draw one moment; whether there is more to come. */
  step(now) {
    if (this.waiting && (!this.to || this.dev < 1)) {
      if (!this.to) paint(this.cv, NONE, { dev: 0, t: now, kind: this.kind });
      return !calm();
    }
    if (!this.to) return false;
    // another range is asked for: a swell goes through the curve that is there, again and again
    if (this.waiting && !this.swell) this.swell = now + 150;
    this.dev = this.born == null ? 1 : clamp((now - this.born) / 1500);
    const m = this.from ? clamp((now - this.moved) / this.takes) : 1;
    // a reading of every second moves the end of the curve, and the rest of it stands
    let since = 0;
    if (this.from && !this.sweep && !this.waiting && this.dev === 1 && !this.swell && this.finger == null && !this.touched) {
      since = this.to.findIndex((v, i) => v !== this.from[i]);
      if (since < 0) since = POINTS - 1;
    }
    this.touched = this.finger != null;
    const ys = m >= 1 ? this.to : this.to.map((v, i) => (v == null || this.from[i] == null ? v : lerp(this.from[i], v, this.sweep ? both(m * 1.7 - (i / (POINTS - 1)) * 0.7) : both(m))));
    if (m >= 1) this.from = null;
    this.ys = ys;
    const swell = this.swell ? (now - this.swell) / 1000 : null, on = swell != null && swell > 0 && swell < 1;
    if (swell >= 1) this.swell = null;
    const how = { dev: this.dev, t: now, kind: this.kind, puff: on ? swell : null, finger: this.finger };
    if (this.painted !== `${this.cv.width},${this.cv.height},${night()}` || !this.whole) since = 0;
    this.painted = paint(this.cv, ys, { ...how, since });
    // what a swell or a finger left is not how it rests
    this.whole = this.dev === 1 && !on && this.finger == null;
    this.line.style.cssText = this.finger == null ? "" : `opacity:1;transform:translateX(${this.finger * this.plot.clientWidth}px)`;
    if (this.dev > 0.35) this.says(this.finger == null ? this.to.at(-1) : at(ys, this.finger));
    return this.dev < 1 || m < 1 || this.swell != null || (this.waiting && !calm());
  }
}
/** Draw every graph under `root` again as it is: the page turned from day to night. */
export const again = (graphs) => graphs.forEach((g) => g.step(performance.now() + 1e6));
