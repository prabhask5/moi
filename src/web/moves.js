/* How things move. Everything rests where it ends; a movement only plays the way there.
   ARCHITECTURE.md § The app (Motion). With Reduce Motion nothing travels: the end is simply there. */
import { FELL, both, clamp, draw, lerp, night, out, part, prints, rest, shows, watch } from "./dots.js";

export const $ = (s, r = document) => r?.querySelector(s) ?? null;
export const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const still = matchMedia("(prefers-reduced-motion: reduce)");
let less = false, rate = 1;
/** Whether nothing should travel. */
export const calm = () => still.matches || less;
/** What the demo's bar sets: less motion, and how fast time goes for movements. */
export const pace = (o) => {
  less = o.less ?? less;
  rate = o.rate ?? rate;
};
export const SPRING = "cubic-bezier(.2,1.2,.3,1)", OUT = "cubic-bezier(.2,1,.3,1)", POP = "cubic-bezier(.2,1.6,.3,1)";
/** Animate an element's style: keyframes, for how long, after how long. */
export const mv = (el, frames, ms, delay = 0, easing = OUT, more = {}) => {
  if (!el || calm()) return null;
  const a = el.animate(frames, { duration: ms, delay, easing, fill: "backwards", ...more });
  a.playbackRate = rate;
  return a;
};
/** After `ms` of a movement's time. Returns what stops it. */
export const after = (ms, then) => {
  const t = setTimeout(then, calm() ? Math.min(ms, 400) : ms / rate);
  return () => clearTimeout(t);
};
/** After `ms` of being there: how long something stands to be read or pressed is as long with Reduce Motion. */
export const stood = (ms, then) => {
  const t = setTimeout(then, ms / (still.matches ? 1 : rate));
  return () => clearTimeout(t);
};
/** Wait that long. */
export const pause = (ms) => new Promise((ok) => after(ms, ok));

/** Whether it is on the screen, or a finger's push away: what is further down has nobody to move for. */
export const near = (el) => {
  const b = el.getBoundingClientRect();
  return b.top < innerHeight + 160 && b.bottom > -160;
};
// ------------------------------------------------------------------ canvases that move
const moving = new Map();
let frame = 0;
let drew = 0;
const tick = (now) => {
  frame = 0;
  // a screen of 120 pictures a second gets 60 of a print
  if (now - drew < 12) return void (frame = requestAnimationFrame(tick));
  drew = now;
  for (const [cv, a] of moving) {
    if (!cv.isConnected) {
      // one frame of grace: a page is put in its place before its prints are
      if (a.lost) moving.delete(cv);
      a.lost = true;
      continue;
    }
    a.lost = false;
    a.ran += (now - a.last) * rate;
    a.last = now;
    const ran = a.ran - a.delay, t = a.forever ? Math.max(0, ran) : clamp(ran / a.ms);
    a.paint(t);
    if (!a.forever && t >= 1) {
      moving.delete(cv);
      a.end?.();
    }
  }
  if (moving.size) frame = requestAnimationFrame(tick);
};
/** What the browser draws round the page is as dark as the page; without a word it follows the device. */
export const edges = (dark = null) => {
  for (const m of $$('meta[name="theme-color"]', document.head)) m.content = (dark ?? /dark/.test(m.media)) ? "#17181F" : "#F5F0E6";
};
/** Paint a canvas from t = 0 to 1; the last movement given to it is the one that runs. With `forever`, t is in ms. */
export const run = (cv, ms, delay, paint, end, forever) => {
  if (!cv) return;
  if (calm()) {
    moving.delete(cv);
    paint(forever ? 0 : 1);
    if (!forever) end?.();
    return;
  }
  moving.set(cv, { last: performance.now(), ran: 0, ms, delay, paint, end, forever });
  paint(0);
  if (!frame) frame = requestAnimationFrame(tick);
};
export const stop = (cv) => moving.delete(cv);
export const isMoving = (cv) => moving.has(cv);
watch({ moving: isMoving, again: (cv) => cv.dataset.p && rest(cv) });

/** Change what a print shows, without drawing it. */
export const put = (cv, o) => {
  cv.dataset.p = JSON.stringify({ ...shows(cv), ...o });
};
/** Waiting: an even screen of dots with a slow swell in it. Where it is known about how long it `takes`, in
 * seconds, the picture comes up out of them meanwhile, and is whole only when it has come. */
export const wait = (cv) => {
  const o = shows(cv);
  run(cv, 1, 0, (t) => draw(cv, { ...o, v: "ghost", dev: o.takes && !calm() ? 0.72 * (1 - Math.exp((-1.8 * t) / (o.takes * 1000))) : 0, t }), null, true);
};
/** The picture comes up out of the even dots; its colours are pulled down under it. */
export const develop = (cv, delay = 0, ms = 900) => {
  const o = shows(cv), p = o.pull || [1, 1, 1];
  if (o.wait) return wait(cv);
  run(cv, ms, delay, (t) => draw(cv, { ...o, dev: part(t, 0, 0.9), t: performance.now() / 4, pull: [out(part(t, 0.05, 0.5)) * p[0], out(part(t, 0.3, 0.85)) * p[1], 1] }), () => rest(cv));
};
/** Other inks over the ones there: the ground, then the colours, which settle into register. */
export const ink = (cv, from, delay = 0, ms = 620) => {
  const o = shows(cv), was = { ...from, wait: undefined };
  run(cv, ms, delay, (t) => {
    const a = both(part(t, 0, 0.62)), b = both(part(t, 0.22, 0.86)), slip = 1 - out(part(t, 0.5, 1));
    draw(cv, was);
    draw(cv, { ...o, keep: true, off: [1.6 + 7 * slip, 1.2 + 4 * slip], pull: [a, b, 0] });
    draw(cv, { ...o, v: "ghost", keep: true, pull: [0, 0, 1], edges: [a, b] });
  }, () => rest(cv));
};
/** One picture's dots become another's, from one side. */
export const morph = (cv, from, delay = 0, ms = 760, side = 0) => {
  const o = shows(cv);
  if (o.wait) return wait(cv);
  run(cv, ms, delay, (t) => {
    const slip = Math.sin(Math.PI * t);
    draw(cv, { ...o, n: from.n, v: from.wait ? "ghost" : from.v, n2: o.n, v2: o.v, m: t, from: [side, 0.5], thin: lerp(from.thin || 0, o.thin || 0, t), off: [1.6 + 5 * slip, 1.2 + 3 * slip] });
  }, () => rest(cv));
};
/** What is left of a blow: 1 at the beginning, swinging to nothing. */
const settle = (t, turns, damp) => (t >= 1 ? 0 : Math.exp(-damp * t) * Math.cos(turns * Math.PI * 2 * t));
/** Something needs the user: twice the whole telephone hops and its handset jumps in the cradle. */
export const ring = (cv, delay = 0) => {
  const o = shows(cv);
  run(cv, 1500, delay, (t) => {
    const k = (t * 2) % 1, on = t < 1 && k < 0.62 ? Math.sin((k / 0.62) * Math.PI) : 0;
    if (!on) return draw(cv, o);
    draw(cv, { ...o, at: { y: -0.03 * Math.abs(Math.sin(t * 75)) * on, rz: 2.6 * Math.sin(t * 150) * on }, hand: { y: -0.065 * Math.abs(Math.sin(t * 150 + 0.6)) * on, rz: 3.4 * Math.sin(t * 150 + 1) * on } });
  }, () => rest(cv));
};
/** One swell through the dots. */
export const puff = (cv, delay = 0, from = [0, 0.5], ms = 900) => {
  const o = shows(cv);
  if (o.wait) return;
  run(cv, ms, delay, (t) => draw(cv, { ...o, puff: t, from }), () => rest(cv));
};
/** Ended: the colour lifts off, the dots shrink away from where it was pressed. */
export const gone = (cv, from = [1, 1], end, delay = 0) => {
  const o = shows(cv);
  run(cv, 620, delay, (t) => draw(cv, { ...o, gone: t, from, pull: [1 - both(part(t, 0.2, 1)), 1 - both(part(t, 0, 0.7)), 1] }), end);
};
/** The colour goes, and some of the dots. */
export const lift = (cv, from, delay = 0) => {
  const o = shows(cv), thin = o.thin || 0;
  run(cv, 700, delay, (t) => draw(cv, { ...o, v: from.v, thin: thin * both(t), pull: [1 - both(part(t, 0.15, 1)), 1 - both(part(t, 0, 0.75)), 1] }), () => (o.wait ? wait(cv) : rest(cv)));
};
/** It went down: it hops, drops, lands crooked and lies there; the colour runs off it last. */
export const falls = (cv, from) => {
  const o = shows(cv);
  run(cv, 980, 0, (t) => {
    const up = part(t, 0, 0.2), fall = part(t, 0.2, 0.42), then = part(t, 0.42, 1), lies = fall >= 1, e = then - 1;
    const turned = lies ? (then >= 1 ? 1 : 1 + 3.4 * e ** 3 + 2.4 * e ** 2) : 0, off = part(then, 0.25, 0.9);
    const at = { y: -0.12 * Math.sin((up * Math.PI) / 2) * (1 - fall * fall) + (lies ? FELL.y + 0.05 * settle(then, 1.6, 6) * (then < 1 ? 1 : 0) : 0), rz: lies ? FELL.rz * turned : -5 * up * (1 - fall) };
    // what it is without its colour is under it, where the colour runs off
    draw(cv, { ...o, at, pull: [1, 1, 0] });
    draw(cv, { ...o, v: from.v, at, keep: true, pull: [1 - both(off), 1 - both(off), 1] });
  }, () => (o.wait ? wait(cv) : rest(cv)));
};
/** Not answering: picture and inks look for each other, come almost together, and part again. */
export const slip = (cv) => {
  const o = shows(cv);
  run(cv, 1, 0, (ms) => {
    const k = (ms % 3400) / 3400;
    const near = k < 0.35 ? both(k / 0.35) : k < 0.5 ? 1 - 0.3 * Math.sin(((k - 0.35) / 0.15) * Math.PI * 2) : 1 - both((k - 0.5) / 0.4);
    draw(cv, { ...o, off: [22 - 17 * near, 13 - 10 * near], at: { x: -0.05 * (1 - near), y: -0.015 * (1 - near), rz: -3 * (1 - near) }, thin: 0.12 });
  }, null, true);
};
/** Answering again: the inks lock into register, and a swell goes out. */
export const back = (cv, end) => {
  const o = shows(cv);
  run(cv, 700, 0, (t) => {
    const q = out(t);
    draw(cv, { ...o, thin: 0.12 * (1 - q), off: [lerp(22, 1.6, q), lerp(13, 1.2, q)], puff: t, from: [0.5, 0.4] });
  }, end);
};
/** Wrong: a shake of the head. */
export const no = (cv, end) => {
  const o = shows(cv);
  run(cv, 520, 0, (t) => draw(cv, { ...o, off: [1.6 + 10 * (1 - t) * Math.sin(t * 32), 1.2] }), end);
};
/** A secret is kept: the typed dots gather into the envelope, and its colours close over them. */
export const seal = (cv) => {
  const o = shows(cv);
  run(cv, 1500, 0, (t) => {
    draw(cv, { ...o, dev: both(part(t, 0, 0.6)), inked: true, pull: [0, 0, 1] });
    if (t <= 0.45) return;
    draw(cv, { ...o, keep: true, pull: [out(part(t, 0.45, 0.8)), out(part(t, 0.6, 1)), 0] });
    draw(cv, { ...o, v: "ghost", keep: true, pull: [0, 0, 1] });
  }, () => rest(cv));
};
/** Touched: it is pressed, and springs back. Its inks tell it from others, so they stay. */
export const touch = (cv) => {
  const o = shows(cv), off = o.off || [1.6, 1.2], lies = o.fell ? FELL : {};
  if (o.wait) return;
  run(cv, 620, 0, (t) => {
    const q = t < 0.18 ? out(t / 0.18) : settle(part(t, 0.18, 1), 1.8, 4.6);
    draw(cv, { ...o, at: { ...lies, s: 1 - 0.1 * q }, off: [off[0] + 5 * q, off[1] + 3 * q] });
  }, () => rest(cv));
};
/** A print that is to show something else: the movement that fits what changed. */
export const turn = (cv, was) => {
  const is = shows(cv);
  if (JSON.stringify(was) === JSON.stringify(is)) return;
  const bare = (o) => o.v === "ghost" || o.wait;
  if (is.n !== was.n) morph(cv, was);
  else if (is.fell && !was.fell && !bare(was)) falls(cv, was);
  else if (bare(is) && !bare(was)) lift(cv, was);
  else if (is.wait) after(700, () => cv.isConnected && shows(cv).wait && wait(cv));
  else if (is.v !== was.v) {
    ink(cv, { ...was, v: bare(was) ? "ghost" : was.v });
    if (bare(was)) after(650, () => cv.isConnected && !isMoving(cv) && puff(cv, 0, [0.5, 0.5], 600));
  } else if (was.wait) develop(cv, 0, 700);
  else rest(cv);
};

// ------------------------------------------------------------------ what arrives on a page
export const rows = (r, delay = 0) =>
  $$(".r", r).filter(near).forEach((e, i) => mv(e, [{ opacity: 0, transform: "translate(8px,6px)" }, { opacity: 1, transform: "none" }], 550, delay + Math.min(i, 6) * 90, SPRING));
export const titles = (r, delay = 0) => $$("h1,h2", r).forEach((h) => mv(h, [{ textShadow: "9px 4px 0 var(--mis)" }, { textShadow: "2px 1.5px 0 var(--mis)" }], 900, delay));
/** A command types itself out. */
export const types = (el, delay, ms) => mv(el, [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0 0 0 0)" }], ms, delay, "steps(26,end)");
/** What turns and what beats while it lasts: a step that runs, the dot of time that is going. */
export const beats = (r) => {
  $$(".st.run", r).forEach((s) => s.getAnimations().length || mv(s, [{ rotate: "0deg" }, { rotate: "360deg" }], 800, 0, "linear", { iterations: Infinity }));
  $$(".lit", r).forEach((c) => c.getAnimations().length || mv(c, [{ scale: "1" }, { scale: "1.5" }, { scale: "1" }], 1800, 0, "ease-in-out", { iterations: Infinity }));
};
/** The dots of the time left, one after another; a day's dots; the dots of a meter. */
export const lines = (r, delay = 0) => {
  $$(".left", r).filter(near).forEach((b) => $$("circle", b).forEach((c, i) => c.classList.contains("lit") || mv(c, [{ scale: "0" }, { scale: "1" }], 260, delay + i * 9, POP)));
  $$(".day", r).filter(near).forEach((s, j) => $$("*", s).forEach((c, i) => mv(c, [{ transform: "scale(0)" }, { transform: "none" }], 260, delay + 60 + Math.min(j, 3) * 110 + i * 14, POP)));
  $$(".meter", r).filter(near).forEach((s, j) => $$("circle", s).forEach((c, i) => mv(c, [{ transform: "scale(.22)" }, { transform: c.style.transform }], 320, delay + 100 + Math.min(j, 5) * 80 + i * 12, POP)));
};
/** Something small changed its state: it pops. */
export const pops = (el, from = 0.2) => mv(el, [{ transform: `scale(${from})` }, { transform: "none" }], 380, 0, POP);
export { night, prints };
