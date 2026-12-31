/* What moi says over a page: one solid box above the places, one at a time. ARCHITECTURE.md § The app
   (Messages). It never covers a question, and never says what the page shows already. */
import { $, SPRING, after, calm, mv, stood } from "./moves.js";
import { esc } from "./words.js";

const CLOSE = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>';
/** The words that stand for the same thing in every app of this kind. */
export const MSG = {
  undo: (t) => ({ t, a: "Undo", ms: 6000, line: true, stays: true }),
  plain: (t, s) => ({ t, s, ms: 4000 }),
  version: () => ({ t: "A new version is ready.", a: "Reload", x: true, stays: true }),
  off: (s) => ({ t: "No signal.", s, ms: 4000, d: "lost" }),
  back: () => ({ t: "Back online.", s: "Everything is new again.", ms: 4000, d: "good" }),
  server: () => ({ t: "Your server isn’t answering.", s: "Nothing is lost. It keeps trying.", a: "Try now", d: "lost", stays: true }),
  refused: (s) => ({ t: "That was not done.", s: s || "Nothing was changed.", x: true, d: "bad", ms: 12000 }),
  out: () => ({ t: "You are signed out.", s: "Sign in to go on.", ms: 6000 }),
  more: (n) => ({ t: n === 1 ? "One more thing needs you." : `${n} more things need you.`, a: "Show", x: true }),
  home: () => ({ t: "Keep moi as an app.", s: "Share, then Add to Home Screen.", x: true, ms: 12000 }),
};
let shown = null;
const next = [];
/** Say it: `kind` tells it from the others, so that one that is said again takes its own place; `then` is what
 * its button does. The answer takes it away. */
export const say = (kind, is, then) => {
  const m = { kind, ...is, then };
  if (shown?.kind === kind) {
    put(shown, m);
    return () => gone(kind);
  }
  const at = next.findIndex((x) => x.kind === kind);
  if (at >= 0) next[at] = m;
  // what goes by itself waits for nobody: the next one takes its place
  else next.push(m);
  if (!shown) come();
  else if (shown.ms) hurry();
  else if (m.ms) {
    // one that stays gives way to what was just done, with its Undo, and comes back after it
    const { el, stop, since, ...stays } = shown;
    next.push(stays);
    leave();
  }
  return () => gone(kind);
};
/** It is not so any more. */
export const gone = (kind) => {
  const at = next.findIndex((x) => x.kind === kind);
  if (at >= 0) next.splice(at, 1);
  if (shown?.kind === kind) leave();
};
/** Nothing is said any more: the page it was about is over. */
export const quiet = () => {
  next.length = 0;
  if (shown) leave();
};
const come = () => {
  const m = next.shift();
  if (!m) return;
  shown = m;
  m.el = document.createElement("div");
  m.el.beside = true;
  $("#stage").append(m.el);
  put(m, m);
  mv(m.el, [{ transform: "translateY(24px)", opacity: 0 }, { transform: "none", opacity: 1 }], 380, 0, SPRING);
};
const put = (was, m) => {
  const e = was.el;
  Object.assign(was, { t: "", s: "", a: "", x: false, d: "", ms: 0, line: false, stays: false, ...m, el: e });
  e.className = `say${was.d ? ` ${was.d}` : ""}`;
  e.setAttribute("role", was.d === "bad" ? "alert" : "status");
  e.innerHTML = `<span>${esc(was.t)}${was.s ? `<small>${esc(was.s)}</small>` : ""}</span>${was.a ? `<button class="do">${esc(was.a)}</button>` : ""}${was.x ? `<button class="no" aria-label="Close">${CLOSE}</button>` : ""}${was.line ? "<u></u>" : ""}`;
  $(".do", e)?.addEventListener("click", async (x) => {
    const b = x.currentTarget;
    // it is on its way out already, or on its way
    if (shown !== was || b.hasAttribute("aria-busy")) return;
    const { then, stays, el } = was;
    if (!stays) leave();
    const going = then?.();
    if (!stays) return;
    if (going?.then) {
      // it stays until it is done, and shows that it is on its way
      was.stop?.();
      Object.assign(was, { ms: 1, line: false });
      $("u", el)?.remove();
      b.setAttribute("aria-busy", "true");
      const still = await going.catch(() => {});
      // it is as it was: so is what is said of it
      if (still === true && shown === was) return void (b.removeAttribute("aria-busy"), (was.ms = 0));
    }
    if (shown === was && b.isConnected) leave();
  });
  $(".no", e)?.addEventListener("click", () => shown === was && leave());
  if (was.line) mv($("u", e), [{ transform: "scaleX(1)" }, { transform: "scaleX(0)" }], was.ms, 0, "linear", { fill: "forwards" });
  was.stop?.();
  was.since = performance.now();
  was.stop = was.ms ? stood(was.ms, () => shown === was && leave()) : null;
};
/** Somebody waits: what stands there has had a second and a half at least. */
const hurry = () => {
  const m = shown;
  if (m.line) return;
  m.stop?.();
  m.stop = stood(Math.max(0, 1500 - (performance.now() - m.since)), () => shown === m && leave());
};
const leave = () => {
  const m = shown;
  shown = null;
  m.stop?.();
  mv(m.el, [{ transform: "none", opacity: 1 }, { transform: "translateY(16px)", opacity: 0 }], 200, 0, "ease-in", { fill: "forwards" });
  after(calm() ? 0 : 200, () => {
    m.el.remove();
    if (!shown) come();
  });
};
