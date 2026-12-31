/* Terminal: the server's own shell, drawn by xterm.js. ARCHITECTURE.md § The app (Terminal).
   A row of keys a phone's keyboard lacks, copying by holding and dragging, two fingers for the size of
   the text, and a connection that comes back by itself: nothing in the shell stops meanwhile. */
import { FitAddon } from "./xterm/fit.mjs";
import { WebLinksAddon } from "./xterm/links.mjs";
import { Terminal as Screen } from "./xterm/xterm.mjs";
import { night } from "./dots.js";
import { mv } from "./moves.js";

const sheet = document.createElement("link");
sheet.rel = "stylesheet";
sheet.href = new URL("./xterm/xterm.css", import.meta.url).href;
document.head.append(sheet);
const KEYS = [["esc", "\x1b"], ["tab", "\t"], ["ctrl", null], ["↑", "\x1b[A"], ["↓", "\x1b[B"], ["←", "\x1b[D"], ["→", "\x1b[C"], ["/", "/"], ["Paste", null]];
const SAID = { "↑": "Up", "↓": "Down", "←": "Left", "→": "Right", "/": "Slash" };
const theme = () => {
  const dark = night();
  return {
    background: dark ? "#0F1016" : "#2B3A8F", foreground: dark ? "#E6E3F4" : "#F5F0E6", cursor: "#FF7EB6", cursorAccent: dark ? "#0F1016" : "#2B3A8F", selectionBackground: "rgba(255,126,182,.45)",
    black: dark ? "#2C3052" : "#1D2869", red: "#FF9C8F", green: "#9CE0BA", yellow: "#FFD98A", blue: "#B9C4F6", magenta: "#FF9DC8", cyan: "#A5DFF0", white: "#F5F0E6", scrollbarSliderBackground: "rgba(255,126,182,.45)", scrollbarSliderHoverBackground: "rgba(255,126,182,.7)", scrollbarSliderActiveBackground: "#FF7EB6", overviewRulerBorder: "rgba(0,0,0,0)",
    brightBlack: "#8F9BD8", brightRed: "#FFB8AE", brightGreen: "#B9ECD0", brightYellow: "#FFE6B0", brightBlue: "#D5D8EC", brightMagenta: "#FF7EB6", brightCyan: "#C6ECF7", brightWhite: "#FFFFFF",
  };
};
/** Run `make`, and wherever it would write a style element, which the page's policy forbids, put its
    rules into a stylesheet of the document instead. Returns what takes them away again. */
const styled = (make) => {
  const mine = [], create = Document.prototype.createElement;
  document.createElement = (name, o) => {
    if (name !== "style") return create.call(document, name, o);
    const sheet = new CSSStyleSheet(), e = create.call(document, "i");
    e.hidden = true;
    Object.defineProperty(e, "textContent", { set: (v) => sheet.replaceSync(v) });
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    mine.push(sheet);
    return e;
  };
  try {
    make();
  } finally {
    delete document.createElement;
  }
  return () => (document.adoptedStyleSheets = document.adoptedStyleSheets.filter((x) => !mine.includes(x)));
};
const kept = (v) => {
  try {
    if (v) localStorage.setItem("moi:text", v);
    else return +localStorage.getItem("moi:text") || 0;
  } catch {
    /* nothing is kept in a private window */
  }
  return 0;
};

export class Terminal {
  /** `place` where it is drawn, `keys` where its row of keys stands, `shell` what is behind it. */
  constructor(place, keys, shell, { wide, locked }) {
    Object.assign(this, { place, shell, ctrl: false, off: new AbortController() });
    const signal = this.off.signal;
    this.term = new Screen({ fontFamily: getComputedStyle(place).getPropertyValue("--mono"), fontSize: kept() || 14, fontWeight: 500, fontWeightBold: 700, theme: theme(), cursorBlink: false, cursorStyle: "block", scrollback: 10000, allowProposedApi: true, macOptionIsMeta: true, overviewRuler: { width: 4 } });
    this.fit = new FitAddon();
    this.term.loadAddon(this.fit);
    this.term.loadAddon(new WebLinksAddon((e, address) => window.open(address, "_blank", "noopener,noreferrer")));
    this.inside = document.createElement("div");
    this.inside.className = "xterm-place";
    place.replaceChildren(this.inside);
    this.unstyled = styled(() => this.term.open(this.inside));
    this.lines();
    this.size();
    this.term.onData((d) => this.sends(d));
    this.last = 0;
    shell.on({ data: (d) => this.closed || ((this.last = performance.now()), this.term.write(d)), anew: () => this.term.reset(), state: (s) => this.says(s), locked, ended: (next) => this.ended(next) });
    shell.resize(this.term.cols, this.term.rows);
    // in the next frame: a size that changes the place it is measured of would be asked for twice in one
    this.seen = new ResizeObserver(() => requestAnimationFrame(() => this.settles()));
    this.seen.observe(place);
    if (!wide) this.row(keys);
    this.touches(signal);
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => (this.term.options.theme = theme()), { signal });
    addEventListener("moi:types", (e) => [...e.detail].forEach((c, i) => setTimeout(() => this.sends(c), i * 60)), { signal });
    addEventListener("moi:cut", (e) => shell.cut?.(e.detail), { signal });
    visualViewport?.addEventListener("resize", () => this.keyboard(), { signal });
    visualViewport?.addEventListener("scroll", () => scrollTo(0, 0), { signal });
    // another device may have used the session meanwhile, at its own width: this one takes it again
    const back = () => !document.hidden && shell.resize(this.term.cols, this.term.rows);
    document.addEventListener("visibilitychange", back, { signal });
    this.term.textarea?.addEventListener("focus", back, { signal });
    if (wide) this.term.focus();
  }
  /** A line is one and a half times as high as its letters, whatever the font measures. */
  lines() {
    this.term.options.lineHeight = 1;
    const high = this.inside.querySelector(".xterm-rows>div").getBoundingClientRect().height;
    if (high) this.term.options.lineHeight = Math.max(1, (this.term.options.fontSize * 1.5) / high);
  }
  /** A keyboard that slides up changes the place ten times on its way: the shell hears of the last. */
  settles() {
    clearTimeout(this.settling);
    this.settling = setTimeout(() => {
      this.size();
      if (this.follows) this.term.scrollToBottom();
      this.follows = false;
    }, 90);
  }
  size() {
    this.fit.fit();
    const { cols, rows } = this.term;
    if (this.was === `${cols}x${rows}`) return;
    this.was = `${cols}x${rows}`;
    this.shell.resize(cols, rows);
  }
  /** The phone's keyboard pushes the shell up; the line you are on is always in view. */
  keyboard() {
    const hidden = innerHeight - visualViewport.height - visualViewport.offsetTop, up = hidden > 120;
    document.body.classList.toggle("typing", up);
    document.documentElement.style.setProperty("--keyboard", `${Math.max(0, hidden)}px`);
    this.follows = true;
    this.settles();
  }
  sends(d) {
    if (this.ctrl && d.length === 1) {
      const c = d.toLowerCase().charCodeAt(0);
      if (c >= 64 && c < 128) d = String.fromCharCode(c & 31);
      this.hold(false);
    }
    this.shell.send(d);
  }
  hold(on) {
    this.ctrl = on;
    this.held?.classList.toggle("on", on);
    this.held?.setAttribute("aria-pressed", on);
  }
  row(keys) {
    keys.innerHTML = KEYS.map(([k]) => `<button class="${k === "Paste" ? "wide" : ""}"${SAID[k] ? ` aria-label="${SAID[k]}"` : ""}>${k}</button>`).join("");
    [...keys.children].forEach((b, i) => {
      const [name, sends] = KEYS[i];
      if (name === "ctrl") this.held = b;
      // the keyboard stays up: the key never takes the focus from the shell
      b.addEventListener("pointerdown", (e) => e.preventDefault());
      b.addEventListener("click", async (e) => {
        e.stopPropagation();
        mv(b, [{ scale: ".92" }, { scale: "1" }], 200);
        if (name === "ctrl") return this.hold(!this.ctrl);
        if (name === "Paste") return this.term.paste(await navigator.clipboard.readText().catch(() => ""));
        this.sends(sends);
      });
    });
  }
  /** Type a command that another page asked for; the user presses return. */
  async types(command) {
    await this.shell.ready;
    // a shell that is still starting would show it twice: once its prompt stands there, nothing comes any more
    for (let i = 0; i < 40 && !(this.last && performance.now() - this.last > 180); i++) await new Promise((ok) => setTimeout(ok, 50));
    this.shell.send(command);
  }
  says(state) {
    this.note?.remove();
    this.note = null;
    if (state === "open") return;
    this.note = document.createElement("div");
    this.note.className = "tty-note";
    this.note.textContent = state;
    this.place.append(this.note);
    mv(this.note, [{ opacity: 0 }, { opacity: 1 }], 220);
  }
  /** The session ended: its lines go out from the bottom up, and the new one's prompt rises. */
  ended(next) {
    const lines = [...this.inside.querySelectorAll(".xterm-rows>div")];
    const goes = lines.map((e, i) => mv(e, [{ opacity: 1 }, { opacity: 0 }], 160, (lines.length - i) * 9, "linear", { fill: "forwards" }));
    const then = () => {
      if (this.closed) return;
      next();
      this.term.scrollToBottom();
      goes.forEach((a) => a?.cancel());
      mv(this.inside, [{ opacity: 0, transform: "translateY(6px)" }, { opacity: 1, transform: "none" }], 320);
    };
    if (goes[0]) goes[0].onfinish = then;
    else then();
  }
  // ---------------------------------------------------------------- fingers
  cell(x, y) {
    const b = this.inside.querySelector(".xterm-screen").getBoundingClientRect(), t = this.term;
    return [Math.max(0, Math.min(t.cols - 1, Math.floor(((x - b.left) / b.width) * t.cols))), Math.max(0, Math.min(t.rows - 1, Math.floor(((y - b.top) / b.height) * t.rows))) + t.buffer.active.viewportY];
  }
  touches(signal) {
    const t = this.term, p = this.place, high = () => p.querySelector(".xterm-screen").clientHeight / t.rows;
    let from = null, hold = 0, picks = null, spread = 0, first = 0, speed = 0, rest = 0;
    const apart = (e) => Math.hypot(e.touches[0].clientX - e.touches[1].clientX, e.touches[0].clientY - e.touches[1].clientY);
    const pick = (a, b) => {
      const [x0, y0, x1, y1] = a[1] * t.cols + a[0] <= b[1] * t.cols + b[0] ? [...a, ...b] : [...b, ...a];
      t.select(x0, y0, (y1 - y0) * t.cols + x1 - x0 + 1);
    };
    p.addEventListener("touchstart", (e) => {
      clearTimeout(hold);
      cancelAnimationFrame(rest);
      if (e.touches.length === 2) {
        spread = apart(e);
        first = t.options.fontSize;
        from = null;
        return;
      }
      const { clientX: x, clientY: y } = e.touches[0];
      from = { x, y, last: y, at: e.timeStamp, part: 0, moved: false };
      speed = 0;
      hold = setTimeout(() => {
        picks = this.cell(x, y);
        pick(picks, picks);
        navigator.vibrate?.(8);
      }, 420);
    }, { signal, passive: true });
    p.addEventListener("touchmove", (e) => {
      e.preventDefault();
      if (e.touches.length === 2 && spread) {
        const size = Math.round(Math.max(9, Math.min(24, (first * apart(e)) / spread)));
        if (size !== t.options.fontSize) {
          t.options.fontSize = size;
          kept(size);
          this.was = "";
          this.lines();
          this.size();
        }
        return;
      }
      if (!from) return;
      const { clientX: x, clientY: y } = e.touches[0];
      if (picks) return pick(picks, this.cell(x, y));
      if (Math.hypot(x - from.x, y - from.y) > 8) {
        clearTimeout(hold);
        from.moved = true;
      }
      if (!from.moved) return;
      const by = from.last - y;
      speed = 0.7 * speed + 0.3 * (by / Math.max(1, e.timeStamp - from.at));
      from.last = y;
      from.at = e.timeStamp;
      from.part += by / high();
      const lines = Math.trunc(from.part);
      from.part -= lines;
      if (lines) t.scrollLines(lines);
    }, { signal, passive: false });
    p.addEventListener("touchend", (e) => {
      clearTimeout(hold);
      if (picks) {
        e.preventDefault();
        picks = null;
        return this.copies();
      }
      if (from?.moved) {
        e.preventDefault();
        let part = from.part, then = performance.now();
        const glide = (now) => {
          part += (speed * (now - then)) / high();
          speed *= Math.pow(0.996, now - then);
          then = now;
          const lines = Math.trunc(part);
          part -= lines;
          if (lines) t.scrollLines(lines);
          if (Math.abs(speed) > 0.02) rest = requestAnimationFrame(glide);
        };
        rest = requestAnimationFrame(glide);
      } else if (from) t.focus();
      from = null;
      spread = 0;
    }, { signal });
  }
  /** What was selected waits for Copy; copying never sends anything to the shell. */
  copies() {
    this.copy?.remove();
    const b = document.createElement("button");
    b.className = "btn k s tty-copy";
    b.textContent = "Copy";
    this.place.append(b);
    this.copy = b;
    mv(b, [{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], 220);
    b.addEventListener("pointerdown", (e) => e.preventDefault());
    b.addEventListener("click", async (e) => {
      e.stopPropagation();
      await navigator.clipboard.writeText(this.term.getSelection()).catch(() => {});
      this.term.clearSelection();
      b.remove();
    });
  }
  close() {
    this.closed = true;
    this.off.abort();
    this.seen.disconnect();
    clearTimeout(this.settling);
    this.shell.close();
    // what it was given last is drawn first: it would go on with it after its end, and find nothing
    this.term.write("", () => (this.term.dispose(), this.unstyled()));
    document.body.classList.remove("typing");
  }
}
