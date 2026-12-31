/* The passcode: the keypad, its lock, and what this device keeps to open by itself.
   ARCHITECTURE.md § The app (Getting in). The keypad has no words of its own and no button that sends:
   the last digit does. The page before moi, the lock and every risky action ask on this one. */
import { draw } from "./dots.js";
import { POP, calm, mv, pause, run } from "./moves.js";
import { icon } from "./parts.js";

export const LEAST = 6, MOST = 12;
const KEYS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "spare", "0", "Delete"];
/** The last dot is seen full for a moment, however soon there is an answer. */
const FULL = 190;
/** "28 seconds", "1:04 minutes". */
export const waitWords = (s) => (s < 60 ? (s === 1 ? "a second" : `${s} seconds`) : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")} minutes`);

// ------------------------------------------------------------------ the lock in its dots
const INKS = ["c", "d", "b", "a"];
/** Where the shackle goes into the body, in hundredths of the picture: its two legs; above them its bow, and
 * what is between them. */
const LEGS = [[25.6, 38.4, 39.6], [61.4, 74.4, 38]], BOW = 27, BETWEEN = 35;
const spare = document.createElement("canvas");
export class Lock {
  constructor(cv) {
    this.cv = cv;
    this.n = 0;
    this.up = 0;
    // in the next frame: what is drawn for the first time is watched from then on, and not in the middle of looking
    this.see = new ResizeObserver(() => requestAnimationFrame(() => this.rest()));
    this.see.observe(cv);
    this.dusk = matchMedia("(prefers-color-scheme: dark)");
    this.dusk.addEventListener("change", (this.again = () => this.rest()));
  }
  close() {
    this.see.disconnect();
    this.dusk.removeEventListener("change", this.again);
  }
  shape(n) {
    const w = this.cv.clientWidth, h = this.cv.clientHeight, big = w > 500;
    return { n: "lock", v: INKS[n % INKS.length], cell: big ? 8 : 4.6, fit: big ? 0.74 : Math.min(0.88, (h * 0.86) / Math.min(w, h)), cy: 0.53, off: big ? [3, 2.2] : [2, 1.5] };
  }
  /** One moment: its inks on the way to those of `n` digits, its shackle `up` of the way. */
  paint(o, up) {
    const { cv } = this, w = cv.clientWidth, h = cv.clientHeight;
    if (!w || !h) return;
    if (!up) return draw(cv, o);
    // the lock as it is, then above the body once more: only the shackle, higher by whole rows of dots
    spare.fixed = [w, h];
    draw(spare, o);
    const x = cv.getContext("2d"), k = cv.width / w, S = Math.min(w, h) * o.fit, X = 0.5 * w - S / 2, Y = o.cy * h - S / 2, row = o.cell * Math.SQRT2;
    const L = Math.round((0.08 * S) / row) * row, at = (u) => Y + (u / 100) * S + o.off[1] / 2, rise = L * up;
    const over = (dy) => {
      x.beginPath();
      x.rect(0, 0, w, at(BOW) + dy);
      x.rect(X + (LEGS[0][1] / 100) * S, 0, ((LEGS[1][0] - LEGS[0][1]) / 100) * S, at(BETWEEN) + dy);
      for (const [a, b, y] of LEGS) x.rect(X + (a / 100) * S, 0, ((b - a) / 100) * S, at(y) + dy);
    };
    x.setTransform(k, 0, 0, k, 0, 0);
    x.clearRect(0, 0, w, h);
    x.drawImage(spare, 0, 0, w, h);
    const ground = spare.getContext("2d").getImageData(1, 1, 1, 1).data;
    x.save();
    over(0);
    x.clip();
    x.fillStyle = `rgb(${ground[0]},${ground[1]},${ground[2]})`;
    x.fillRect(0, 0, w, h);
    // the legs go on into the body, as far as they come out of it
    for (const [a, b, y] of LEGS) {
      const l = X + (a / 100) * S, r = ((b - a) / 100) * S, top = at(y) - L;
      x.drawImage(spare, l * k, top * k, r * k, L * k, l, top + L - rise, r, L);
    }
    over(-rise);
    x.clip();
    x.drawImage(spare, 0, -rise, w, h);
    x.restore();
  }
  rest() {
    this.paint(this.shape(this.n), this.up);
  }
  /** So many digits stand there: it has their inks. */
  shows(n) {
    if (n === this.n) return;
    const was = this.shape(this.n), is = this.shape(n);
    this.n = n;
    run(this.cv, 260, 0, (t) => this.paint(t < 1 ? { ...was, n2: "lock", v2: is.v, m: t, from: [0.5, 0.5] } : is, 0));
  }
  shakes() {
    mv(this.cv, [0, -12, 10, -6, 0].map((x) => ({ transform: `translateX(${x}px)` })), 400);
  }
  /** Right: the shackle springs up, and the body stays where it is. */
  opens() {
    const o = this.shape(this.n), spring = (t) => 1 + 1.9 * Math.pow(t - 1, 3) + 0.9 * Math.pow(t - 1, 2);
    return new Promise((ok) => run(this.cv, 520, 0, (t) => this.paint(o, (this.up = t < 1 ? Math.max(0, spring(t)) : 1)), ok));
  }
}

// ------------------------------------------------------------------ the keypad
/** What is wrong with a passcode: `said`, or `until` when the next one is taken. */
export class Pad {
  /** On `el`, asking for `digits`. `done(typed)` resolves when it was right, and throws what the server
   * said when it was not. `passkey` where there is one; `title` and `line` where it has words; `spare` a
   * word on the key beside the zero, `below` a button under the keys, and what each does. */
  constructor(el, o) {
    Object.assign(this, { el, typed: "", early: [], busy: false, until: 0 }, o);
    el.innerHTML = `${o.title === undefined ? "" : `<h1>${o.title}</h1><p class="quiet pad-line">${o.line}</p>`}<div class="digits" role="status"></div><p class="tells" role="alert"></p><div class="pad-keys">${KEYS.map((k) => (k === "spare" ? `<span class="pad-spare"></span>` : `<button class="${k === "Delete" ? "word" : "key"}" data-pad="${k}">${k}</button>`)).join("")}</div>${o.passkey ? `<button class="btn b use" data-pad="passkey">${icon("passkey")}Use a passkey</button>` : ""}${o.below ? `<button class="btn use" data-pad="below">${o.below[0]}</button>` : ""}`;
    [this.dots, this.line_, this.keys] = [".digits", ".tells", ".pad-keys"].map((s) => el.querySelector(s));
    this.word(o.spare);
    this.many(o.digits);
    this.off = new AbortController();
    const signal = this.off.signal;
    // a finger's press counts when it goes down: whoever types fast lifts the last one late
    el.addEventListener("pointerdown", (e) => {
      const b = e.target.closest("[data-pad]");
      if (!b || ["passkey", "below"].includes(b.dataset.pad) || e.button) return;
      e.preventDefault();
      this.hit = performance.now();
      this.press(b.dataset.pad, b);
    }, { signal });
    el.addEventListener("click", (e) => {
      const b = e.target.closest("[data-pad]");
      if (!b) return;
      e.stopPropagation();
      if (b.dataset.pad === "passkey") return this.asks();
      if (b.dataset.pad === "below") return this.below[1]();
      if (!this.hit || performance.now() - this.hit > 900) this.press(b.dataset.pad, b);
      this.hit = 0;
    }, { signal });
    addEventListener("keydown", (e) => {
      if (e.metaKey || e.ctrlKey || e.altKey || !el.isConnected || el.closest("[inert]") || e.target.matches?.("input,textarea")) return;
      const k = /^\d$/.test(e.key) ? e.key : e.key === "Backspace" ? "Delete" : null;
      if (!k) return;
      e.preventDefault();
      this.press(k, this.keys.querySelector(`[data-pad="${k}"]`));
    }, { signal });
    if (o.until) this.waits(o.until);
  }
  close() {
    this.off.abort();
    clearTimeout(this.timer);
    this.lock?.close();
  }
  /** The key beside the zero: a word and what it does, or nothing. */
  word(spare) {
    const e = this.keys.querySelector(".pad-spare");
    e.innerHTML = spare ? `<button class="word" data-pad="${spare[0]}"${spare[2] ? ` aria-label="${spare[2]}"` : ""}>${spare[0]}</button>` : "";
    this.extra = spare;
  }
  many(n) {
    this.digits = n;
    while (this.dots.children.length > n) this.dots.lastChild.remove();
    while (this.dots.children.length < n) this.dots.append(document.createElement("i"));
    this.dots.classList.toggle("tight", n > 8);
    this.set(this.typed);
  }
  set(typed) {
    this.typed = typed;
    [...this.dots.children].forEach((d, i) => d.classList.toggle("on", i < typed.length));
    this.dots.setAttribute("aria-label", `${typed.length} of ${this.digits} digits`);
    this.lock?.shows(typed.length);
  }
  say(words) {
    this.line_.textContent = words;
    if (words) mv(this.line_, [{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }], 240);
  }
  press(k, b) {
    if (b) mv(b, [{ scale: ".92" }, { scale: "1" }], 220, 0, POP);
    if (this.extra && k === this.extra[0]) return this.busy || this.extra[1](this);
    if (this.until > Date.now()) return;
    if (this.busy) return void (k !== "Delete" && this.early.push(k));
    const next = k === "Delete" ? this.typed.slice(0, -1) : this.typed + k;
    if (this.typed.length === 0 && k !== "Delete") this.say("");
    this.set(next);
    if (k !== "Delete") mv(this.dots.children[next.length - 1], [{ scale: ".3" }, { scale: "1" }], 260, 0, POP);
    if (next.length >= this.digits) this.full(next);
  }
  async full(typed) {
    this.busy = true;
    const seen = pause(FULL);
    // it is on its way: the dots hop one after another, and where it takes longer, words say what for
    [...this.dots.children].forEach((d, i) => d.style.setProperty("--i", i));
    const hops = setTimeout(() => this.dots.classList.add("checking"), FULL), long = this.meanwhile && setTimeout(() => this.say(this.meanwhile), 1100);
    const still = () => (clearTimeout(hops), clearTimeout(long), this.dots.classList.remove("checking"));
    try {
      const then = await Promise.all([this.done(typed, this), seen]).then(([r]) => r);
      still();
      if (then !== "on") return;
    } catch (e) {
      await seen;
      still();
      if (e.closed) this.set("");
      else await this.wrong(e.until ? "" : e.said || e.message || "Not that one.", e.until);
    }
    this.busy = false;
    const typedOn = this.early.splice(0);
    typedOn.forEach((k) => this.press(k));
  }
  /** Not that one: the dots shake, and are empty again. */
  async wrong(said, until) {
    this.early = [];
    this.lock?.shakes();
    mv(this.dots, [0, -10, 8, -5, 0].map((x) => ({ transform: `translateX(${x}px)` })), 400);
    if (until) this.waits(until);
    else this.say(said);
    await pause(calm() ? 0 : 380);
    this.set("");
  }
  /** None is taken until then: it says how long, and counts down. */
  waits(until) {
    clearTimeout(this.timer);
    this.until = until;
    const tick = () => {
      const s = Math.ceil((until - Date.now()) / 1000), on = s > 0;
      this.keys.classList.toggle("resting", on);
      this.keys.querySelectorAll("[data-pad]").forEach((b) => b.setAttribute("aria-disabled", on));
      this.line_.setAttribute("role", "status");
      this.line_.textContent = on ? `Too many tries. Again in ${waitWords(s)}.` : "";
      if (on) this.timer = setTimeout(tick, (until - Date.now()) % 1000 + 20);
      else this.line_.setAttribute("role", "alert");
    };
    tick();
  }
  async asks() {
    if (this.busy) return;
    this.busy = true;
    const b = this.el.querySelector('[data-pad="passkey"]'), shows = setTimeout(() => b.setAttribute("aria-busy", "true"), 160);
    try {
      if ((await this.passkey(this)) !== "on") return;
    } catch (e) {
      if (!e.closed) this.say(e.message);
    } finally {
      clearTimeout(shows);
      b.removeAttribute("aria-busy");
    }
    this.busy = false;
  }
}

// ------------------------------------------------------------------ what this device keeps
/* So that moi's lock opens with no signal: not the passcode, but what 600,000 rounds make of it with a
   salt of this device's own. It hides what is on the screen; it is no key to the server. */
const b64 = (b) => btoa(String.fromCharCode(...new Uint8Array(b))), raw = (t) => Uint8Array.from(atob(t), (c) => c.charCodeAt(0));
const rounds = async (typed, salt) => {
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(typed), "PBKDF2", false, ["deriveBits"]);
  return b64(await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt, iterations: 600_000 }, key, 256));
};
export const verifier = async (typed) => {
  const salt = crypto.getRandomValues(new Uint8Array(16));
  return `${b64(salt)}.${await rounds(typed, salt)}`;
};
export const matches = async (typed, kept) => {
  const [salt, is] = (kept || ".").split(".");
  return !!is && (await rounds(typed, raw(salt))) === is;
};
/** How long this device waits after so many wrong ones: the server's own rule. */
export const waitAfter = (wrong) => (wrong < 5 ? 0 : Math.min(30_000 * 2 ** Math.min(wrong - 5, 20), 3_600_000));
