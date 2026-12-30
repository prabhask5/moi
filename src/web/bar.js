/* The bar of a journey: what is happening, the keys of a music player, and the line, which is how far it is.
   It lies over the page and takes no room of it. Collapsed it is the dot in the page's margin that the demo's
   sign folds into too, and the line is a thin ring in it: between the two it is one line that bends. ARCHITECTURE.md § The app (The demo). */
import { calm } from "./moves.js";
import { real } from "./clock.js";
import { esc } from "./words.js";

const FOLD = 520, RING = 0.3, STEPS = 120, INSET = 16, LINE = 97, GAP = 3.2;
const mix = (a, b, t) => a + (b - a) * t;
const ease = (t) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);
const SIGNS = { journeyBack: "M5 5v14M19 5 9 12l10 7z", back: "M15 5l-7 7 7 7", pause: "M8 5v14M16 5v14", play: "M8 5v14l11-7z", on: "M9 5l7 7-7 7", journeyOn: "M5 5l10 7-10 7zM19 5v14", fold: "M20 4l-6 6M14 5v5h5M4 20l6-6M10 19v-5H5", stop: "M10 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4M15 8l4 4-4 4M19 12H9" };
const key = (does, name, sign = does) => `<button type="button" data-b="${does}" aria-label="${name}" title="${name}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="${SIGNS[sign]}"/></svg></button>`;

/** The box between the two forms. */
const boxAt = ({ bar, ring }, e) => {
  const w = mix(bar.w, ring.w, e);
  return { w, h: mix(bar.h, ring.h, e), x: mix(bar.x + bar.w / 2, ring.x + ring.w / 2, e) - w / 2, y: mix(bar.y, ring.y, e) };
};
/** The line as points: straight at 0, a ring at 1. */
const bend = (shape, e, box) => {
  const length = mix(shape.bar.w - INSET * 2, 2 * Math.PI * shape.ring.w * RING, e), turn = 2 * Math.PI * e, from = -(turn / 2) * (1 - e), p = [[0, 0]];
  let x = 0, y = 0;
  for (let i = 0; i < STEPS; i++) {
    const a = from + (turn * (i + 0.5)) / STEPS;
    p.push([(x += (Math.cos(a) * length) / STEPS), (y += (Math.sin(a) * length) / STEPS)]);
  }
  const xs = p.map((q) => q[0]), ys = p.map((q) => q[1]), l = Math.min(...xs), r = Math.max(...xs), t = Math.min(...ys), b = Math.max(...ys);
  // it never leaves its box: on the way it is drawn smaller, and further in
  const rim = mix(5, shape.ring.w * (0.5 - RING), e), size = Math.min(1, (box.w - 2 * rim) / (r - l), (box.h - 2 * rim) / Math.max(b - t, 1)), tall = ((b - t) * size) / 2;
  const middle = Math.max(box.y + tall + rim, Math.min(box.y + box.h - tall - rim, mix(box.y + LINE, box.y + box.h / 2, e)));
  return { length, p: p.map(([px, py]) => [(px - (l + r) / 2) * size + box.x + box.w / 2, (py - (t + b) / 2) * size + middle]) };
};
const piece = (p, from, to) => {
  const a = from * STEPS, b = to * STEPS, on = (s) => {
    const k = Math.min(STEPS - 1, Math.floor(s));
    return [mix(p[k][0], p[k + 1][0], s - k), mix(p[k][1], p[k + 1][1], s - k)];
  };
  const along = [on(a)];
  for (let i = Math.ceil(a + 0.01); i < b; i++) along.push(p[i]);
  along.push(on(b));
  return `M${along.map(([x, y]) => `${x.toFixed(2)} ${y.toFixed(2)}`).join("L")}`;
};
const partAt = (ends, far) => {
  const i = ends.findIndex((end) => far < end);
  return i < 0 ? ends.length - 1 : i;
};

/** Lays the bar over the page. `player` says what is, and is told what was pressed. */
export const lay = (player) => {
  const e = document.createElement("div");
  e.className = "journey";
  e.dataset.over = "";
  e.setAttribute("role", "region");
  e.setAttribute("aria-label", "The journey");
  e.innerHTML = `<svg aria-hidden="true"><rect class="box"/><g></g><path class="stands" d="M-3.5-7v14l10.5-7z"/></svg><div class="j-face"><div class="j-words"><p aria-live="polite"></p>${key("fold", "Collapse")}${key("stop", "Stop the journey")}</div><div class="j-keys">${key("journeyBack", "The journey before")}${key("back", "The part before")}${key("pause", "Stand still")}${key("on", "The next part")}${key("journeyOn", "The next journey")}</div><div class="along" role="slider" tabindex="0" aria-label="Where the journey is" aria-valuemin="1"></div></div><i class="at"></i><button type="button" class="ring" aria-label="Open the bar"></button>`;
  document.body.append(e);
  const $ = (s) => e.querySelector(s), box = $(".box"), face = $(".j-face"), ring = $(".ring"), stands = $(".stands"), along = $(".along"), words = $("p");
  const store = (v) => {
    try {
      if (v === undefined) return sessionStorage.getItem("moi/demo:folded") === "1";
      sessionStorage.setItem("moi/demo:folded", v ? "1" : "0");
    } catch {
      /* a browser that keeps nothing: it is open again */
    }
    return false;
  };
  let to = store() ? 1 : 0, f = to, shown = -1, drag = null, shape = null, last = 0, before = real.now(), frame = 0, paths = [], cut = "";
  const measure = () => {
    const of = (n) => ({ x: n.offsetLeft, y: n.offsetTop, w: n.offsetWidth, h: n.offsetHeight });
    shape = { bar: of(face), ring: of($(".at")), corner: parseFloat(getComputedStyle(face).borderRadius) || 14 };
    last = 0;
  };
  const folds = (on) => {
    to = on ? 1 : 0;
    store(on);
    says();
    (on ? ring : $('[data-b="fold"]')).focus({ preventScroll: true });
  };
  /** Whatever is said of it, as it is now. */
  const says = () => {
    const n = player.now();
    if (!n) return;
    const parts = player.parts(), at = player.part(), text = drag === null ? player.says() : parts[partAt(player.ends(), drag)].name;
    if (words.textContent !== text) words.innerHTML = `<span>${esc(text)}</span>`;
    face.inert = to === 1;
    ring.inert = to === 0;
    const off = (b, is) => ($(`[data-b="${b}"]`).disabled = is);
    off("journeyBack", n.journey === 0 && player.early("journey"));
    off("back", at === 0);
    off("on", at + 1 >= parts.length);
    off("journeyOn", player.last());
    const p = $('[data-b="pause"]'), name = n.held ? "Go on" : "Stand still";
    if (p.title !== name) {
      p.title = name;
      p.setAttribute("aria-label", name);
      p.querySelector("path").setAttribute("d", SIGNS[n.held ? "play" : "pause"]);
    }
    along.setAttribute("aria-valuemax", parts.length);
    along.setAttribute("aria-valuenow", at + 1);
    along.setAttribute("aria-valuetext", parts[at].name);
    const as = `${n.journey}:${parts.length}`;
    if (as !== cut) {
      cut = as;
      $("g").innerHTML = parts.map(() => "<path/><path class=\"done\"/>").join("");
      paths = [...e.querySelectorAll("g path")];
      shown = -1;
      last = 0;
    }
  };
  const draw = () => {
    frame = real.frame(draw);
    if (!player.now()) return;
    // Terminal's margin is narrower than the others', and so is the dot
    if ($(".at").offsetWidth !== shape.ring.w) measure();
    const now = real.now(), passed = now - before, far = drag ?? player.far();
    before = now;
    if (shown < 0) shown = far;
    const apart = far - shown, moves = f !== to || drag !== null || Math.abs(apart) > 0.004;
    // at rest it is a pixel further every second or so, and need not be drawn for every frame
    if (!moves && now - last < 90) return;
    shown = drag ?? (Math.abs(apart) < 2e-4 ? far : shown + apart * (1 - Math.exp(-(moves ? passed : now - last) / 160)));
    last = now;
    says();
    f = calm() ? to : to > f ? Math.min(to, f + passed / FOLD) : Math.max(to, f - passed / FOLD);
    const t = ease(f), b = boxAt(shape, t), set = (n, k, v) => n.getAttribute(k) !== v && n.setAttribute(k, v);
    for (const [k, v] of Object.entries({ x: b.x, y: b.y, width: b.w, height: b.h, rx: mix(shape.corner, shape.ring.w / 2, t) })) set(box, k, v.toFixed(2));
    box.style.filter = `drop-shadow(${3 - 1.5 * t}px ${3 - 1.5 * t}px 0 var(--pink))`;
    face.style.opacity = Math.max(0, 1 - t * 4);
    face.style.visibility = t > 0.4 ? "hidden" : "";
    face.style.transform = t > 0 ? `translate(${b.x + b.w / 2 - shape.bar.x - shape.bar.w / 2}px,${b.y - shape.bar.y}px) scale(${b.w / shape.bar.w})` : "";
    const { p, length } = bend(shape, t, b), gap = mix(GAP, 0, t) / length / 2, ends = player.ends(), on = drag === null ? -1 : partAt(ends, drag);
    ends.forEach((end, i) => {
      const start = ends[i - 1] ?? 0, a = start + gap, z = Math.max(a + 0.001, end - gap), done = Math.max(0, Math.min(1, (shown - start) / (end - start))), thick = String((i === on ? 11 : 6) * (1 - t) + shape.ring.w * 0.13 * t);
      const [under, line] = [paths[i * 2], paths[i * 2 + 1]];
      if (!line) return;
      set(under, "d", piece(p, a, z));
      set(line, "d", done > 0 ? piece(p, a, a + (z - a) * done) : "");
      set(under, "stroke-width", thick);
      set(line, "stroke-width", thick);
    });
    set(stands, "transform", `translate(${b.x + b.w / 2 + 0.3} ${b.y + b.h / 2}) scale(${shape.ring.w / 48})`);
    stands.style.opacity = player.now().held && t > 0.9 ? 1 : 0;
  };
  const at = (x) => Math.max(0, Math.min(0.999, (x - shape.bar.x - INSET) / (shape.bar.w - INSET * 2)));
  const drags = (x) => {
    drag = at(x.clientX);
    says();
  };
  const lets = (goes) => {
    const was = drag;
    drag = null;
    if (goes && was !== null) player.go(partAt(player.ends(), was));
    says();
  };
  along.addEventListener("pointerdown", (x) => {
    along.setPointerCapture(x.pointerId);
    drags(x);
  });
  along.addEventListener("pointermove", (x) => drag !== null && drags(x));
  along.addEventListener("pointerup", () => lets(true));
  along.addEventListener("pointercancel", () => lets(false));
  along.addEventListener("keydown", (x) => (x.key === "ArrowLeft" ? player.go(Math.max(0, player.part() - 1)) : x.key === "ArrowRight" && player.on("part")));
  ring.addEventListener("click", () => folds(false));
  face.addEventListener("click", (x) => {
    const b = x.target.closest("[data-b]")?.dataset.b;
    if (b === "fold") return folds(true);
    if (b === "stop") return player.stop();
    if (b === "pause") return player.stand(!player.now().held);
    if (b === "back" || b === "journeyBack") return player.back(b === "back" ? "part" : "journey");
    if (b === "on" || b === "journeyOn") return player.on(b === "on" ? "part" : "journey");
  });
  measure();
  addEventListener("resize", measure);
  says();
  draw();
  return {
    says,
    /** Folded for a moment, and open again after it; who folded it finds it folded. */
    aside: (on) => {
      if (store()) return;
      to = on ? 1 : 0;
      says();
    },
    off: () => {
      removeEventListener("resize", measure);
      real.unframe(frame);
      e.remove();
    },
  };
};
