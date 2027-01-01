/* The hand of a journey: it moves to what it presses, writes letter by letter and pushes the page, where it
   can be seen. What it presses is the app's own, and does what it does. ARCHITECTURE.md § The app (The demo). */
import { $, $$, calm } from "./moves.js";
import { isSkipping, real, rests, turn } from "./clock.js";

let gone = false, finger = null, at = null;
const tick = async (ms) => {
  await rests(ms);
  // the journey was stopped: what its hand was in the middle of is not gone on with
  if (gone) await new Promise(() => {});
};
/** Waits, as long as a person would. */
export const rest = tick;
export const isWide = () => matchMedia("(min-width: 900px) and (min-height: 501px), (min-width: 900px) and (pointer: fine), (min-width: 1000px)").matches; // (as in app.js)
const seen = (e) => e.getClientRects().length > 0 && !e.closest("[inert],[data-over]") && getComputedStyle(e).visibility !== "hidden";
const all = (what) => $$(what, document.body).filter(seen);
/** What is asked for comes, or the journey says that it did not. */
export const until = async (find, what, seconds = 12) => {
  for (let i = 0; i < seconds * 25; i++) {
    const found = find();
    if (found) return found;
    await tick(40);
    // on a jump that was no time at all, and what is waited for may really have to be fetched
    if (isSkipping() && i > 2) await (i > 60 ? new Promise((ok) => real.later(ok, 4)) : turn());
  }
  throw new Error(`There is no ${what}`);
};
export const there = (what, nth = 0) => until(() => all(what)[nth], what);
export const away = (what) => until(() => !all(what).length, `end of ${what}`, 40);
/** Waits for words on the page. */
export const says = (words) => until(() => $("#stage")?.innerText.includes(words) || isSkipping(), `"${words}"`);
const front = () => all(".sheet").at(-1) || document.body;
/** What is pressed by its words: what lies in front first. */
const named = (words) =>
  until(() => {
    const f = front();
    return all("button,[data-go],a").find((b) => f.contains(b) && !b.disabled && (b.getAttribute("aria-label") || b.textContent).trim().startsWith(words));
  }, `"${words}" to press`);
const moving = () => document.getAnimations().filter((a) => a.playState === "running" && a.effect?.getComputedTiming().endTime !== Infinity && !a.effect?.target?.closest?.("[data-over],.hand,.say u"));
/** Nothing is on its way any more. */
export const settled = async () => {
  // on a jump it is worked out how long that would have been
  if (isSkipping()) return tick(80 + Math.min(3000, Math.max(0, ...moving().map((a) => (a.effect.getComputedTiming().endTime - (a.currentTime || 0)) / (a.playbackRate || 1)))));
  for (let i = 0, quiet = 0; i < 120 && quiet < 2; i++) {
    quiet = moving().length ? 0 : quiet + 1;
    await tick(40);
  }
};

// ------------------------------------------------------------------ the finger
const put = () => (finger.style.translate = `${at.x}px ${at.y}px`);
const both = (t) => (t < 0.5 ? 2 * t * t : 1 - (2 - 2 * t) ** 2 / 2);
/** Something that goes from 0 to 1, frame by frame. */
const over = (ms, step) =>
  new Promise((ok) => {
    if (isSkipping()) return void tick(ms).then(() => ok(step(1)));
    const from = performance.now(), frame = () => {
      if (gone) return;
      const t = isSkipping() ? 1 : Math.min(1, (performance.now() - from) / ms);
      step(t);
      if (t < 1) requestAnimationFrame(frame);
      else ok();
    };
    frame();
  });
const take = () => {
  if (finger?.isConnected) return finger;
  finger = document.createElement("i");
  finger.className = "hand";
  finger.setAttribute("aria-hidden", "true");
  at ??= { x: innerWidth * 0.7, y: innerHeight + 60 };
  document.body.append(finger);
  put();
  return finger;
};
const go = async (x, y, ms) => {
  const f = take(), from = { ...at }, far = Math.hypot(x - from.x, y - from.y);
  f.classList.add("on");
  await over(ms ?? Math.min(800, 300 + far * 0.8), (t) => {
    const k = both(t);
    at = { x: from.x + (x - from.x) * k, y: from.y + (y - from.y) * k };
    put();
  });
};
/** The hand is taken away, so that what it did can be looked at. */
export const lift = () => finger?.classList.remove("on", "down");
export const begin = () => {
  gone = false;
};
export const end = () => {
  gone = true;
  finger?.remove();
  finger = at = null;
};
/** Scrolls as a thumb does. */
const rolls = async (s, to, ms = 900) => {
  const from = s.scrollTop, top = Math.max(0, Math.min(to, s.scrollHeight - s.clientHeight));
  if (Math.abs(top - from) > 2) await over(calm() ? 1 : ms, (t) => (s.scrollTop = from + (top - from) * both(t)));
};
/** Until it stands where it can be seen, if it doesn't already. */
const reach = async (e) => {
  const s = e.closest(".scroll,.sheet,.side");
  if (!s || s.scrollHeight <= s.clientHeight + 2) return;
  const b = e.getBoundingClientRect(), r = s.getBoundingClientRect(), foot = Math.min(b.bottom, b.top + 120);
  if (b.top > Math.max(r.top, 0) + 125 && foot < Math.min(r.bottom, innerHeight) - 105) return;
  await rolls(s, s.scrollTop + (b.top + foot) / 2 - (r.top + r.height * 0.5));
};
/** Moves to something and presses it. */
export const press = async (what, { nth = 0, quick } = {}) => {
  const find = typeof what === "string" ? () => there(what, nth) : what;
  await find();
  if (!quick) await settled();
  await reach(await find());
  const e = await find(), b = e.getBoundingClientRect();
  await go(b.left + b.width / 2, b.top + Math.min(b.height / 2, 60), quick ? 200 : undefined);
  const f = take();
  f.classList.add("down");
  await tick(quick ? 40 : 170);
  // what stood there may have been drawn anew meanwhile
  (e.isConnected ? e : await find()).click();
  // what the browser itself has to do for it, as going back, is no time of the page's
  if (isSkipping() && !quick) await new Promise((ok) => real.later(ok, 4));
  await tick(quick ? 60 : 120);
  f.classList.remove("down");
  if (!quick) (await tick(100), lift());
};
export const tap = (words) => press(() => named(words));
/** A passcode, on the app's own keys. */
export const keys = async (digits) => {
  await there("[data-pad]");
  await settled();
  for (const d of digits) await press(`[data-pad="${d}"]`, { quick: true });
  lift();
};
/** Writes into a field, letter by letter. */
export const write = async (what, words) => {
  await press(what);
  const f = await there(what);
  // on a phone the browser would make room for a keyboard that nobody types on
  const touched = matchMedia("(hover: none)").matches;
  if (touched) f.classList.add("typed");
  else f.focus({ preventScroll: true });
  for (let i = 1; i <= words.length; i++) {
    f.value = words.slice(0, i);
    f.dispatchEvent(new Event("input", { bubbles: true }));
    if (!isSkipping()) await tick(48);
  }
  if (isSkipping()) await tick(48 * words.length);
  await tick(300);
  f.blur();
  f.classList.remove("typed");
};
/** Takes another word from a list: the phone's own list is the phone's, and is not shown. */
export const choose = async (what, value) => {
  const l = await there(what);
  await reach(l);
  const b = l.getBoundingClientRect();
  await go(b.left + b.width / 2, b.top + b.height / 2);
  await tick(300);
  l.value = value;
  l.dispatchEvent(new Event("change", { bubbles: true }));
  await tick(200);
  lift();
};
/** Goes along something with the finger down, as over a graph. */
export const along = async (what) => {
  const e = await there(what);
  await settled();
  await reach(e);
  const b = e.getBoundingClientRect(), y = b.top + b.height / 2, tells = (kind) => e.dispatchEvent(new PointerEvent(kind, { bubbles: true, clientX: at.x, clientY: at.y }));
  await go(b.left + 12, y);
  take().classList.add("down");
  tells("pointerdown");
  for (let i = 1; i <= 24; i++) {
    await go(b.left + 12 + ((b.width - 24) * i) / 24, y, 50);
    tells("pointermove");
  }
  await tick(300);
  tells("pointerleave");
  lift();
};
/** Pulls something down, and lets it go. */
export const pull = async (what, far = 150) => {
  const e = await there(what);
  await settled();
  await reach(e);
  const b = e.getBoundingClientRect(), x = b.left + b.width / 2, y = b.top + b.height / 2, tells = (kind) => e.dispatchEvent(new PointerEvent(kind, { bubbles: true, clientX: at.x, clientY: at.y }));
  await go(x, y);
  take().classList.add("down");
  tells("pointerdown");
  for (let i = 1; i <= 8; i++) {
    await go(x, y + (far * i) / 8, 40);
    tells("pointermove");
  }
  tells("pointerup");
  lift();
};
/** Pushes the page up or down. Without `to`, until its end. */
export const scroll = async (to = 1e6, ms = 1700) => {
  await settled();
  const s = all(".sheet .scroll,.scroll").at(-1);
  if (s) await rolls(s, to, ms);
};
/** Something by its words comes into the middle of the page. */
export const show = async (what) => {
  await settled();
  const e = await there(what), s = e.closest(".scroll");
  if (s) await rolls(s, s.scrollTop + e.getBoundingClientRect().top - s.getBoundingClientRect().top - 150, 1100);
};
