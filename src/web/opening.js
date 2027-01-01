/* moi opens: the television of its icon is switched on, and its stars open onto the page behind it.
   ARCHITECTURE.md § The app (Motion). Its print with the screen off is one picture; the screen, the
   planet and every place a dot can stand are television.json. */
import { INK, both, clamp, lerp, night, out, part } from "./dots.js";
import { calm, run, stop } from "./moves.js";

const DOT = 90, LINE = 170, WIDE = 290, TALL = 400, CALM = 700, PLANET = 800, STARS = 980, PLANET_THERE = 1260, NEAR = 1500, OPENS = 1820, THERE = 2020, END = 2360;
/** So long the page turns into the first picture, with the television on it; then it is switched on. */
const COMES = 220;
const PITCH = 20;
let tv = null;
/** Fetch what it is drawn from. */
export const load = async (base) => {
  const picture = new Image();
  picture.src = `${base}/television-${night() ? "night" : "day"}.webp`;
  const [set] = await Promise.all([fetch(`${base}/television.json`).then((r) => r.json()), picture.decode()]);
  tv = { ...set, picture, shape: Object.fromEntries(["scr", "planet", "ring"].map((k) => [k, new Path2D(set[k])])) };
};
const chance = (a, b) => {
  const v = Math.sin(a * 127.1 + b * 311.7) * 43758.5453;
  return v - Math.floor(v);
};
const discs = (x, each) => {
  x.beginPath();
  tv.d.forEach(([a, b, r], i) => {
    const q = each(a, b, r, i);
    if (q <= 0.3) return;
    x.moveTo(a + q, b);
    x.arc(a, b, q, 0, 7);
  });
};
/** One moment of it: `ms` since it was switched on, on a page of W by H, the television `size` wide. */
const moment = (cv, ms, W, H, size) => {
  const dpr = Math.min(2, devicePixelRatio || 1), x = cv.getContext("2d"), dark = night(), P = INK[dark ? "night" : "day"];
  const [left, top, right, bottom] = tv.box, mx = (left + right) / 2, my = (top + bottom) / 2, sky = dark ? "#4A5DD6" : "#2B3A8F";
  if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) {
    cv.width = Math.round(W * dpr);
    cv.height = Math.round(H * dpr);
  }
  // the screen comes closer until it is all of the page
  const s0 = size / 1024, full = 1.32 * Math.max(W / ((right - left) * s0), H / ((bottom - top) * s0)), near = both(part(ms, NEAR, THERE));
  const s = s0 * Math.exp(Math.log(full) * near), X = lerp(W / 2 + (mx - 512) * s0, W / 2, near), Y = lerp(H / 2 + (my - 512) * s0, H / 2, near);
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  x.globalCompositeOperation = "source-over";
  x.globalAlpha = 1;
  x.fillStyle = near >= 1 ? sky : P.paper;
  x.fillRect(0, 0, W, H);
  x.setTransform(dpr * s, 0, 0, dpr * s, dpr * (X - mx * s), dpr * (Y - my * s));
  if (near < 1) x.drawImage(tv.picture, 0, 0, 1024, 1024);
  x.save();
  if (near < 1) x.clip(tv.shape.scr);
  const w2 = (right - left) / 2 + 20, h2 = (bottom - top) / 2 + 20;
  x.fillStyle = "#FBF8F1";
  if (ms > DOT && ms < TALL) {
    // a dot of light, a line, the whole screen
    const a = out(part(ms, DOT, LINE)), b = out(part(ms, LINE, WIDE)), c = both(part(ms, WIDE, TALL)), rw = lerp(9 * a, w2, b), rh = lerp(lerp(9 * a, 5, b), h2, c);
    x.globalAlpha = 1 - 0.75 * c;
    x.beginPath();
    x.ellipse(mx, my, rw, rh, 0, 0, 7);
    if (b > 0.5) x.rect(mx - rw, my - rh, 2 * rw, 2 * rh);
    x.fill();
    x.globalAlpha = 1;
  }
  if (ms > WIDE) {
    // static, that calms into stars
    const quiet = both(part(ms, CALM, STARS)), tall = part(ms, WIDE, TALL) * h2, f = Math.floor(ms / 62);
    discs(x, (a, b, r, i) => (Math.abs(b - my) > tall ? 0 : lerp(quiet < 1 ? PITCH * 0.66 * Math.pow(chance(i, f), 1.4) : 0, r, quiet)));
    x.fill();
  }
  const planet = part(ms, PLANET, PLANET_THERE);
  if (planet > 0) {
    x.save();
    if (planet < 1) {
      discs(x, (a, b) => PITCH * 0.8 * out(clamp(planet * 1.7 - (Math.hypot(a - mx, b - my) / w2) * 0.7)));
      x.clip();
    }
    x.fillStyle = "#FF7EB6";
    x.fill(tv.shape.planet);
    x.fillStyle = "#FDC2D9";
    x.fill(tv.shape.ring, "evenodd");
    x.fillStyle = sky;
    x.clip(tv.shape.scr);
    x.beginPath();
    for (const [a, b, r] of tv.p) {
      x.moveTo(a + r, b);
      x.arc(a, b, r, 0, 7);
    }
    x.fill();
    x.restore();
  }
  const open = part(ms, OPENS, END);
  if (open > 0) {
    // the stars grow into holes, and the page is behind them
    const reach = Math.hypot(W, H) / 2 / s;
    x.globalCompositeOperation = "destination-out";
    x.globalAlpha = clamp(open * 4);
    discs(x, (a, b, r) => Math.max(r, PITCH * 0.82 * both(clamp(open * 1.5 - (Math.hypot(a - mx, b - my) / reach) * 0.5))));
    x.fill();
  }
  x.restore();
};
/** Play it over all of the window; `page` puts the page behind it, as soon as its stars open or it is tapped. */
export const opens = (page) => {
  const host = document.body;
  if (calm() || !tv) return page();
  const cv = document.createElement("canvas");
  cv.className = "opening";
  host.append(cv);
  let there = false;
  const home = () => {
    if (there) return;
    there = true;
    page();
  };
  const end = () => {
    stop(cv);
    home();
    cv.remove();
  };
  cv.addEventListener("click", (e) => {
    e.stopPropagation();
    end();
  });
  // the time a phone needs to build the page behind it is no part of it: it goes on from where it was
  let lost = 0, built = 0;
  run(cv, 1, 0, (at) => {
    if (built) lost += Math.max(0, at - built - 34);
    built = 0;
    const ms = Math.max(0, at - lost - COMES);
    if (ms >= END) return end();
    if (ms >= OPENS && !there) {
      home();
      built = at;
    }
    const W = cv.clientWidth, H = cv.clientHeight;
    moment(cv, ms, W, H, Math.min(330, W * 0.85));
  }, null, true);
};
