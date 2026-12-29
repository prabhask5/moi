/* Two films that are fetched only when they are needed: the prints that turn into each other while the whole
   app isn't ready, and the bulb of a page that went dark. ARCHITECTURE.md § The app (Motion). */
import { clamp, draw, rest } from "./dots.js";
import { calm, run, stop } from "./moves.js";

const THINGS = ["phone", "envelope", "bulb", "key", "computer", "bell", "tag", "loupe", "ticket", "door", "box", "plug"], SETS = ["a", "b", "c", "d", "h", "b", "a", "h", "d", "g", "c", "e"];
const TURN = 2600, TAKES = 950;
/** A row of prints in the middle of `host`, each turning into the next thing a moment after its neighbour.
 * What comes back takes it away. */
export const way = (host, wide) => {
  const el = document.createElement("div");
  el.className = "way";
  el.setAttribute("role", "status");
  el.setAttribute("aria-label", "moi is on its way");
  el.innerHTML = "<canvas></canvas>".repeat(wide ? 6 : 4);
  host.append(el);
  [...el.children].forEach((cv, i) => {
    let stands = -1;
    const thing = (n) => THINGS[(i * 5 + n) % 12], set = (n) => SETS[(i + n) % 12];
    run(cv, 1, 0, (ms) => {
      if (calm()) return draw(cv, { n: thing(0), v: set(0), fit: 0.94 });
      if (ms < 900 + i * 120) return draw(cv, { n: thing(0), v: set(0), dev: clamp((ms - i * 120) / 900), t: ms, fit: 0.94, from: [0, 0.5] });
      const u = Math.max(0, ms - i * 170), turn = Math.floor(u / TURN), m = turn ? Math.min(1, (u - turn * TURN) / TAKES) : 1;
      if (m >= 1) {
        if (stands !== turn) draw(cv, { n: thing(turn), v: set(turn), fit: 0.94 });
        stands = turn;
      } else draw(cv, { n: thing(turn - 1), v: set(turn - 1), n2: thing(turn), v2: set(turn), m, from: [0, 0.5], fit: 0.94 });
    }, null, true);
  });
  return () => {
    [...el.children].forEach(stop);
    if (calm()) return el.remove();
    el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 260, fill: "forwards" }).onfinish = () => el.remove();
  };
};
/** The bulb: on, a flicker, out; one more try; dark. */
export const dark = (cv) => {
  if (calm()) return rest(cv);
  let was = null;
  run(cv, 1, 0, (ms) => {
    const t = ms % 5200;
    const on = t < 1300 ? 1 : t < 1380 ? 0 : t < 1500 ? 1 : t < 1560 ? 0 : t < 1800 ? 1 : t < 3300 ? Math.max(0, 1 - (t - 1800) / 420) : t < 3380 ? 0.7 : t < 3460 ? 0 : t < 3560 ? 0.9 : t < 3900 ? Math.max(0, 1 - (t - 3560) / 300) : 0;
    const k = on.toFixed(2);
    if (k === was) return;
    was = k;
    draw(cv, on >= 1 ? { n: "bulb", v: "yes", cell: 4.6 } : on <= 0 ? { n: "bulb", v: "ghost", cell: 4.6, thin: 0.12 } : { n: "bulb", v: "yes", n2: "bulb", v2: "ghost", m: 1 - on, cell: 4.6, from: [0.5, 0.4] });
  }, null, true);
};
