/* moi, the app: which page is shown, how it is laid out on a phone and on a computer, how one page
   becomes the next, and what every button does. ARCHITECTURE.md § The app.
   Pages are functions of what the server sends (pages.js, asking.js). Where it comes from is `source`:
   the server (server.js), or in the demo an invented one in this tab (demo.js). */
import "./upright.js";
import { atDusk, load, night, print, prints, rest, restAll, shows } from "./dots.js";
import { $, $$, OUT, POP, SPRING, after, back, beats, calm, develop, edges, gone as lifted, ink, isMoving, lift, lines, morph, mv, near, no, pause, puff, put, ring, rows, seal, slip, stop, titles, touch, types, wait } from "./moves.js";
import { Graph, again } from "./graph.js";
import { GHOST, METRICS, RANGES, button, coming, dot, icon, list, one, row, step } from "./parts.js";
import * as pages from "./pages.js";
import * as asking from "./asking.js";
import { patch } from "./patch.js";
import { imprint, stamps } from "./stamp.js";
import * as opening from "./opening.js";
import * as settings from "./settings.js";
import { MSG, gone, quiet, say } from "./messages.js";
import { capital, clock, esc, plural, roughly } from "./words.js";

export const BASE = location.pathname === "/demo" || location.pathname.startsWith("/demo/") ? "/demo" : "";
const HERE = new URL(".", import.meta.url).pathname.replace(/\/$/, "");
const stage = $("#stage"), rail = $("#rail");
// (A phone on its side is none: there it asks to be turned, and what is under that stays as it was.)
const computer = matchMedia("(min-width: 900px) and (min-height: 501px), (min-width: 900px) and (pointer: fine), (min-width: 1000px)");
const agent = navigator.userAgent, phone = /iPhone/.test(agent), pad = /iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
export const ui = {
  choice: { range: 1, mcp: 0, logs: 0, window: 0, root: 1 },
  verifier: phone ? "Face ID" : pad || /Macintosh/.test(agent) ? "Touch ID" : "your passkey",
  device: phone ? "iPhone" : pad ? "iPad" : /Macintosh/.test(agent) ? "Mac" : /Android/.test(agent) ? "phone" : "computer",
  standalone: matchMedia("(display-mode: standalone)").matches || navigator.standalone === true,
};
/** Text is as large as this device has it set: on an iPhone or iPad its own text size, elsewhere the
 * browser's. */
const sized = () => {
  const e = document.createElement("i"), root = document.documentElement;
  // a name only Apple's engine takes
  if (phone || pad) e.style.font = "-apple-system-body";
  const apple = !!e.style.font;
  document.body.append(e);
  const t = Math.min(1.7, Math.max(0.85, parseFloat(getComputedStyle(apple ? e : root).fontSize) / (apple ? 17 : 16) || 1));
  e.remove();
  if (t === 1) root.style.removeProperty("--t");
  else root.style.setProperty("--t", `${t}px`);
  root.classList.toggle("big", t > 1.15);
};
sized();
addEventListener("visibilitychange", () => document.hidden || sized());
let D = null, source = null, skew = 0;
export const now = () => Math.floor((source?.now?.() ?? Date.now()) / 1000) + skew;
export const data = () => D;

// ------------------------------------------------------------------ where we are
const ROUTES = [
  [/^\/$/, "home", "home"],
  [/^\/apps$/, "apps", "apps"],
  [/^\/apps\/([^/]+)$/, "app", "apps"],
  [/^\/terminal$/, "terminal", "terminal"],
  [/^\/mcp-sessions$/, "mcp", "mcp"],
  [/^\/mcp-sessions\/([^/]+)\/root$/, "root", "mcp"],
  [/^\/mcp-sessions\/([^/]+)\/writes$/, "writes", "mcp"],
  [/^\/server$/, "server", "server"],
  [/^\/server\/secrets\/([^/]+)$/, "replace", "server"],
  [/^\/server\/(metrics|backups|adguard|secrets|logs|devbox)$/, null, "server"],
  [/^\/settings$/, "settings", ""],
  [/^\/settings\/passcode\/new$/, "another", ""],
  [/^\/settings\/(passcode|devices|tokens|notifications|links|about)$/, null, ""],
  [/^\/approve\/([^/]+)$/, "approval", "home"],
  [/^\/setup\/([^/]+)$/, "setup", ""],
  [/^\/signin$/, "signin", ""],
  [/^\/passkey$/, "offer", ""],
  [/^\/oauth\/authorize$/, "adding", ""],
];
const VIEWS = { ...pages, ...settings, ...asking };
const ORDER = ["home", "approval", "apps", "app", "terminal", "mcp", "root", "writes", "server", "metrics", "backups", "adguard", "secrets", "replace", "logs", "devbox", "settings", "notifications", "passcode", "another", "devices", "tokens", "links", "about"];
const TABS = [["home", "Home", "/"], ["apps", "Apps", "/apps"], ["terminal", "Terminal", "/terminal"], ["mcp", "MCP", "/mcp-sessions"], ["server", "Server", "/server"]];
/** The pages that need nobody signed in. */
const OPEN = ["setup", "signin", "adding"];
const find = (path) => {
  for (const [re, name, tab] of ROUTES) {
    const m = path.match(re);
    if (m) return { name: name || m[1], arg: name ? m[1] && decodeURIComponent(m[1]) : undefined, tab, path };
  }
  return { name: "missing", tab: "", path };
};
const path = () => location.pathname.slice(BASE.length) || "/";
let at = null, view = null, graphs = [], html = "", timers = [], term = null;
/** After `ms`, unless another page is shown by then. */
const later = (ms, then) => {
  const here = view;
  const stops = after(ms, () => here === view && then());
  timers.push(stops);
  return stops;
};

// ------------------------------------------------------------------ how a page is laid out
const needs = () => D?.needs.length || 0;
const chip = () => {
  if (ui.away) return `<span class="chip off">${ui.away.off ? "No signal" : "Not answering"}${ui.away.at ? ` · ${roughly(now() - ui.away.at)}` : ""}</span>`;
  const w = D?.mcp?.windows || [], root = w.find((x) => x.kind === "root"), write = w.find((x) => x.kind === "write");
  if (root) return `<button class="chip full" data-go="/mcp-sessions/${esc(root.grant)}/root">root is on</button>`;
  return write ? `<button class="chip writes" data-go="/mcp-sessions/${esc(write.grant)}/writes">writes · ${roughly(write.until - now())}</button>` : "";
};
const all = () => D?.pages !== "mcp";
const bar = (v) => {
  const right = v.right ?? `${chip()}${all() ? `<button class="hb" data-do="link" aria-label="Copy a context link">${icon("link")}</button>` : ""}<button class="hb" data-go="/settings" aria-label="Settings">${icon("settings")}</button>`;
  const lead = v.back ? `<button class="back" ${v.back[2] ? `data-do="${v.back[2]}"` : `data-go="${v.back[0]}"`}>${icon("back")}<span>${v.back[1]}</span></button>` : '<span class="logo">moi</span>';
  return `<header class="bar">${lead}<span class="hr">${v.alone ? "" : right}</span></header>`;
};
const tabs = (on) => (all() ? `<nav class="tabs" aria-label="moi">${TABS.map(([k, t, go]) => `<button class="${k === on ? "on" : ""}" data-go="${go}"${k === on ? ' aria-current="page"' : ""}>${icon(k)}${k === "home" && needs() ? `<em data-k="badge">${needs()}</em>` : ""}${t}</button>`).join("")}</nav>` : "");
/** What a page says, as HTML for this screen. */
const lay = (v, tab) => {
  const wide = computer.matches;
  if (v.gate) return '<div class="gate" data-own></div>';
  if (v.terminal) return `${wide ? "" : bar(v)}<div class="tty" role="region" aria-label="Terminal"><div class="screen" data-own></div><div class="keys" data-own></div></div>${wide ? "" : tabs(tab)}`;
  const title = v.title ? `<h1>${v.title}</h1>` : "", sub = v.sub ? `<p class="quiet">${v.sub}</p>` : "";
  const head = v.end ? `<div class="head"><div>${title}${sub}</div>${v.end}</div>` : title || sub ? `<div class="plain-head">${title}${sub}</div>` : "";
  const acts = v.acts ? `<footer class="acts">${v.acts}</footer>` : "";
  const lead = wide && v.back?.[0] && (v.column || !TABS.some(([, , go]) => go === v.back[0])) ? `<button class="back" data-go="${v.back[0]}">${icon("back")}<span>${v.back[1]}</span></button>` : "";
  const logo = wide && v.logo ? '<span class="logo big">moi</span>' : "";
  const inside = `<div class="body${v.acts ? " acting" : ""}${v.top ? " top" : ""}">${logo}${lead}${v.before || ""}${v.stamp ? `<div class="stamped">${v.stamp}</div>` : ""}${head}${v.body}${wide ? acts : ""}</div>`;
  return `<div class="scroll${["split", "large", "column", "middle"].filter((k) => v[k]).map((k) => ` ${k}`).join("")}"${/<(button|a|input|select|textarea)\b(?![^>]* disabled)/.test(inside) ? "" : ' tabindex="0"'}>${v.art ? `<div class="art">${v.art}</div>` : ""}${inside}</div>${wide ? "" : bar(v)}${wide ? "" : acts}${wide || v.alone || v.acts || v.bare || (v.right !== undefined && !v.tab && v.right === "") ? "" : tabs(v.tab ?? tab)}`;
};
const drawRail = () => {
  const wide = computer.matches;
  document.body.classList.toggle("alone", !at || (OPEN.includes(at.name) || ["offer", "another"].includes(at.name) || !D));
  if (!wide || !D || document.body.classList.contains("alone")) return rail.replaceChildren();
  const tab = at.tab, w = chip().replace(/(writes · [^<]+)/, "$1 left");
  const h = `<span class="logo">moi</span>${all() ? TABS.map(([k, t, go]) => `<button class="${k === tab ? "on" : ""}" data-go="${go}"${k === tab ? ' aria-current="page"' : ""}>${icon(k)}<span>${t}</span><em>${k === "home" && needs() ? needs() : ""}</em></button>`).join("") : `<button class="${tab === "mcp" ? "on" : ""}" data-go="/mcp-sessions">${icon("mcp")}<span>MCP</span><em>${needs() || ""}</em></button>`}<div class="grow"></div>${w}${all() ? `<button data-do="link">${icon("link")}<span>Context link</span></button>` : ""}<button class="${at.path.startsWith("/settings") ? "on" : ""}" data-go="/settings">${icon("settings")}<span>Settings</span></button>`;
  if (rail.childElementCount) patch(rail, h);
  else rail.innerHTML = h;
  marks();
};
const missing = () => ({ art: one("plug", GHOST, 200, { cell: 4.6 }), title: "moi has no such page", sub: "The link may be old.", body: button("To Home", { b: 1, go: "/" }), back: ["/", "Home"] });
/** A page that breaks takes only itself: the places and the rest of moi go on. */
const broken = () => ({ art: print("bulb", "yes", 200, { cell: 4.6 }), broke: true, title: "This page went dark", sub: "Your server goes on. Only this page stopped.", body: `<div class="wideish">${button("Try again", { b: 1, k: 1, do: "broke:again" })}<div class="gap"></div>${button("Reload", { b: 1, do: "reload" })}</div>`, back: ["/", "Home"] });
const page = () => {
  if (ui.broke === at.path) return broken();
  try {
    return drawn();
  } catch (e) {
    ui.broke = at.path;
    console.error(e);
    return broken();
  }
};
const drawn = () => {
  const wide = computer.matches, cx = { D, ui, wide, now: now(), arg: at.arg };
  ui.now = cx.now;
  if (at.name === "terminal") return { terminal: true };
  if (ui.stopped && !OPEN.includes(at.name)) return stoppedPage();
  if (at.name === "home" && D.settings.none_rings && D.pages !== "mcp" && !D.boot) return pages.noPhone(cx);
  // a page of something this server does not have
  if (["metrics", "backups", "adguard", "secrets", "logs", "devbox"].includes(at.name) && !D[at.name]) return missing();
  return (VIEWS[at.name] || missing)(cx);
};
const stoppedPage = () => ({ art: one("computer", GHOST, 200, { cell: 4.6, fit: 1.02 }), title: "moi has stopped", sub: "The server runs, and so do your apps. moi itself doesn't: nothing is watched, backed up or approved.", body: `<div class="card pad"><b>Terminal still works</b><div class="field mono command">sudo systemctl restart moi</div>${button("Open in Terminal", { b: 1, k: 1, do: "terminal", on: "sudo systemctl restart moi" })}</div>` });

// ------------------------------------------------------------------ graphs
const listen = (root, how) => {
  graphs = graphs.filter((g) => g.el.isConnected || (g.off(), false));
  $$(".graph", root).forEach((el, i) => {
    const m = el.dataset.metric, r = +el.dataset.range, known = graphs.find((g) => g.el === el);
    if (known && known.r === r) return;
    const g = known || Object.assign(new Graph(el, METRICS[m]), { off: () => {} });
    g.off();
    g.r = r;
    let first = true;
    g.waits();
    g.off = source.graph(m, RANGES[r].key, el.dataset.of || "", (values, max) => {
      g.max = max;
      const ys = values.map((v) => (v == null ? null : Math.max(0.02, Math.min(0.97, v / max))));
      if (!known && first) how === "quiet" || !near(el) ? g.stands(ys) : g.comes(ys, 260 + Math.min(i, 2) * 160);
      else if (first) g.ranges(ys);
      else g.reads(ys);
      first = false;
    });
    if (!known) graphs.push(g);
  });
};

// ------------------------------------------------------------------ one page becomes the next
const scroller = () => $(".scroll", view);
const big = (root) => $$(".art canvas[data-p]", root);
const finish = (v) => {
  if (v.stamps) $$("canvas.stamp", view).forEach((c) => imprint(c));
};
/** The page that is on its way out: it changes no more. */
let leaving = null;
/** Draw the page that is shown again: only what changed changes, and what somebody reads stays where it is. */
export const refresh = (how) => {
  if (!view || !at || (!D && !OPEN.includes(at.name))) return;
  if (ui.lost || leaving === view) return;
  const v = page(), next = lay(v, at.tab);
  drawRail();
  if (next === html) return;
  html = next;
  const s = scroller(), reads_ = s?.scrollTop > 40 && $$("[data-k]", s).find((e) => e.getBoundingClientRect().top >= s.getBoundingClientRect().top), top = reads_ && reads_.getBoundingClientRect().top;
  const headline = $("h1", view)?.textContent, cx = patch(view, next, how);
  if (reads_?.isConnected && !how?.whole) s.scrollTop += reads_.offsetTop && reads_.getBoundingClientRect().top - top;
  // where the page became another one, everything on it is new, and nothing need be found
  if (how?.glow && $("h1", view)?.textContent === headline) for (const n of cx.came) if (n.nodeType === 1 && n.matches(".list>[data-k],.grid>[data-k]")) mv(n, [{ outline: "3px solid var(--pink)", outlineOffset: "0px" }, { outline: "3px solid var(--pink)", outlineOffset: "2px", offset: 0.6 }, { outline: "3px solid transparent", outlineOffset: "5px" }], 1600);
  // a command of root's types itself out as it comes
  if (at.name === "root") cx.came.filter((n) => n.matches?.(".ln")).forEach((n, i) => types($(".cmd", n), Math.min(i, 6) * 120, 380));
  listen(view, "quiet");
  finish(v);
  marks();
  icons();
};
/** What a page still asks when it is left, nobody answers any more: whoever waits for the answer hears so. */
const drops = (old) =>
  $$(".over-page", old).forEach((w) => {
    if (w.shut) return;
    w.shut = true;
    w.onshut?.();
  });
/** Show a page: its prints come out of the ones that were there, its words slide in after them. */
const show = (to, how = {}) => {
  const last = at, old = view?.isConnected ? view : null, first = !old;
  timers.forEach((t) => t());
  timers = [];
  closeTerminal();
  at = to;
  const v = page(), was = old ? big(old).map(shows) : [];
  html = lay(v, at.tab);
  view = document.createElement("section");
  view.className = "view";
  view.innerHTML = html;
  stage.append(view);
  drawRail();
  restAll(prints(view));
  finish(v);
  marks();
  if (v.gate) mounts(v);
  else keypad = keypad?.close?.() ?? null;
  if (v.broke) part("./way.js").then((m) => $(".art canvas", view) && m.dark($(".art canvas", view)));
  const s = scroller();
  if (s) s.addEventListener("scroll", () => s.parentElement.classList.toggle("under-bar", s.scrollTop > 6), { passive: true });
  const i0 = ORDER.indexOf(last?.name), i1 = ORDER.indexOf(at.name), backward = i1 >= 0 && i0 > i1, P = big(view), hero = how.rect;
  if (old) {
    drops(old);
    mv(old, hero ? [{ opacity: 1 }, { opacity: 0 }] : [{ opacity: 1, transform: "none" }, { opacity: 0, transform: `translateX(${backward ? 14 : -14}px)` }], 220, 0, "ease-in", { fill: "forwards" });
  }
  // every other page goes, also one that was under the page that has just gone by itself
  const goes = $$(":scope>.view", stage).filter((x) => x !== view);
  goes.forEach((x) => (x.inert = true));
  if (goes.length) after(calm() || !old ? 0 : 230, () => goes.forEach((x) => x.remove()));
  // whoever comes back to the middle of a page finds it as it was
  const midway = how.scroll > 40;
  if (midway && !how.still) mv($(".scroll", view), [{ opacity: 0 }, { opacity: 1 }], 200);
  if (!how.still && !midway) {
    mv($(".body", view), [{ opacity: 0, transform: `translateX(${backward ? -18 : 18}px)` }, { opacity: 1, transform: "none" }], 450, 120);
    rows(view, 160);
    titles(view, 80);
    lines(view, 200);
    if (!computer.matches) mv($(".acts", view), [{ transform: "translateY(30px)", opacity: 0 }, { transform: "none", opacity: 1 }], 420, 160);
    $$(".tabs .on .fill,#rail .on .fill").forEach((f) => mv(f, [{ transform: "translate(-7px,-5px)", opacity: 0 }, { transform: "translate(1.8px,1.5px)", opacity: 1 }], 420, 60, POP));
    $$(".hub canvas,.app canvas", view).filter(near).forEach((c, i) => develop(c, 60 + Math.min(i, 12) * 70, 700));
  }
  beats(view);
  listen(view, how.still || midway ? "quiet" : "");
  if (hero && P[0]) {
    const b = P[0].getBoundingClientRect();
    mv(P[0], [{ transformOrigin: "0 0", transform: `translate(${hero.left - b.left}px,${hero.top - b.top}px) scale(${hero.width / b.width},${hero.height / b.height})` }, { transformOrigin: "0 0", transform: "none" }], 520, 0, "cubic-bezier(.3,1.1,.4,1)");
    P.slice(1).forEach((c, i) => develop(c, 200 + i * 90));
  } else if (!how.still && !midway) arrive(v, P, was, last, first, backward);
  $$("canvas[data-p]", view).forEach((c) => shows(c).wait && !isMoving(c) && wait(c));
  if (v.terminal && !how.locked) openTerminal();
  if (how.scroll && s) s.scrollTop = how.scroll;
  lives();
  if (old && !v.terminal && !v.gate) focusTitle();
};
const focusTitle = () => {
  const h = $("h1", view);
  if (!h) return;
  h.tabIndex = -1;
  h.focus({ preventScroll: true });
};
const PROOF = ["pa", "pb", "pc"];
const arrive = (v, P, was, last, first, backward) => {
  // a crowd comes as one: each of them dot by dot is more than a phone draws in time
  if (P.length > 12) return P.forEach((c, i) => mv(c, [{ opacity: 0, transform: "scale(.7)" }, { opacity: 1, transform: "none" }], 340, i * 12));
  // what is applied starts from the white prints that were asked about
  if (at.name === "approval" && ui.approval?.state === "applying") return;
  if (at.name === "approval" && ["denied", "expired"].includes(ui.approval?.state)) P.forEach((c, i) => lift(c, { v: PROOF[i % 3] }, 150 + i * 120));
  else if (first || !was.length || (last?.name === "approval" && ui.approval?.state !== "done")) P.forEach((c, i) => develop(c, i * 90));
  else P.forEach((c, i) => morph(c, was[i % was.length], Math.min(i, 9) * 40, 760, backward ? 0 : 1));
  const yes = ui.approval?.state === "done";
  if (v.stamp) stamps($("canvas.stamp", view), view, yes ? 450 : 700, () => yes && P.forEach((c, i) => puff(c, i * 60, [0.5, 1.5])));
};
/** What a page keeps doing while it is shown. */
const lives = () => {
  const P = big(view);
  if (at.name === "home" && needs() && !D.boot && !D.settings.none_rings) later(1300, () => P.slice(0, needs()).forEach((c, i) => ring(c, i * 130)));
  if (["home", "mcp"].includes(at.name)) {
    const swell = () => {
      if (!document.hidden) big(view).forEach((c, i) => !isMoving(c) && puff(c, i * 90, [-0.2, 0.5], 700));
      later(10000, swell);
    };
    later(10000, swell);
  }
};
/** Go to a page of the app. */
let turns = 0;
/** How far down each page was when it was left: who goes back to it is there again. */
const places = new Map();
export const go = async (to, how = {}) => {
  if (!to.startsWith("/")) return;
  const turn = ++turns;
  const [bare, query = ""] = to.split("?"), next = find(bare);
  // from a page that is open to anybody (the setup's last step), where nothing of the server is here yet
  if (!D && ![...OPEN, "missing"].includes(next.name)) return start(to);
  // the page that is there already: its beginning, not the same page once more
  if (!how.stay && !how.replace && view?.isConnected && at?.path === bare && !query && !ui.lost) return scroller()?.scrollTo({ top: 0, behavior: calm() ? "auto" : "smooth" });
  if (view?.isConnected && at) places.set(at.path, scroller()?.scrollTop || 0);
  if (!how.stay) history[how.replace ? "replaceState" : "pushState"]({ n: (history.state?.n || 0) + 1 }, "", BASE + bare + (query ? `?${query}` : ""));
  if (next.name === "terminal") {
    // opened by its address, there is no page yet for the passkey's question to stand over: its own, empty
    if (!view) show(next, { ...how, locked: true });
    const inside = await unlock();
    // somebody went on while it asked
    if (turn !== turns) return;
    if (!inside) return at === next ? go("/", { replace: true }) : history.back();
    if (at === next) return openTerminal();
  }
  if (next.name === "approval") ask(next.arg);
  if (next.name !== "tokens") ui.token = null;
  if (next.name === "replace") ui.saved = null;
  if (next.name !== "secrets") hidden(false);
  const fed = ["root", "writes"].includes(next.name) && feed(next.arg, next.name, true);
  show(next, how);
  // whoever is in is no longer told to sign in
  if (!OPEN.includes(next.name)) gone("out");
  // there they all stand
  if (next.name === "home") (told.clear(), gone("more"));
  if (fed) fed.then(() => at === next && refresh());
};
addEventListener("popstate", () => go(path() + location.search, { stay: true, scroll: places.get(path()) }));
computer.addEventListener("change", () => view && show(at, { still: true }));
atDusk(() => redraw());
/** Every canvas again, where the ink changed under it. */
export const redraw = () => {
  $$("canvas.stamp").forEach((c) => imprint(c));
  prints(document).forEach((c) => isMoving(c) || rest(c));
  again(graphs);
  icons();
};

// ------------------------------------------------------------------ over a page
/** Something that rises over the page: a question, or the passkey. */
/** A window is put away by its handle, too: pulled down a little, or quickly. */
const pulls = (w) => {
  const grip = $(".grip", w), s = $(".sheet", w);
  let from = null, when = 0;
  const by = (e) => Math.max(0, e.clientY - from);
  grip.addEventListener("pointerdown", (e) => {
    from = e.clientY;
    when = performance.now();
    try {
      grip.setPointerCapture(e.pointerId);
    } catch {
      /* the hand of a journey is no pointer */
    }
  });
  grip.addEventListener("pointermove", (e) => from !== null && (s.style.translate = `0 ${by(e)}px`));
  const lets = (e) => {
    if (from === null) return;
    const far = by(e), quick = far > 24 && far / (performance.now() - when) > 0.5;
    from = null;
    if (e.type === "pointerup" && (far > 70 || quick)) return shut(w);
    s.style.translate = "";
    mv(s, [{ translate: `0 ${far}px` }, { translate: "0 0" }], 220);
  };
  grip.addEventListener("pointerup", lets);
  grip.addEventListener("pointercancel", lets);
};
export const sheet = (inside, closes = true) => {
  const w = document.createElement("div");
  w.className = "over-page";
  w.from = document.activeElement;
  w.beside = true;
  w.innerHTML = `<div class="shade"></div><div class="sheet" role="dialog" aria-modal="true" tabindex="-1">${inside}</div>`;
  const h = $("h2", w);
  if (h) $(".sheet", w).setAttribute("aria-label", h.textContent);
  view.append(w);
  // what was tapped leads here
  $$(".going").forEach((b) => b.classList.remove("going"));
  prints(w).forEach(rest);
  mv($(".shade", w), [{ opacity: 0 }, { opacity: 1 }], 260);
  mv($(".sheet", w), [{ transform: "translateY(105%)" }, { transform: "none" }], 460);
  // the second half of the tap that opened it is not for what came under the finger
  let skips = false;
  for (const kind of ["pointerdown", "click"])
    w.addEventListener(
      kind,
      (e) => {
        const again = e.isTrusted && tap && performance.now() - tap.at < 350 && Math.hypot(e.clientX - tap.x, e.clientY - tap.y) < 24;
        if (!again && !(kind === "click" && skips)) return void (skips = false);
        skips = kind === "pointerdown";
        e.stopPropagation();
        e.preventDefault();
      },
      true,
    );
  $(".shade", w).addEventListener("click", () => closes && shut());
  $(".sheet", w).focus({ preventScroll: true });
  if (closes && $(".grip", w)) pulls(w);
  return w;
};
export const shut = (w = $(".over-page", view)) => {
  if (!w || w.shut) return;
  w.shut = true;
  w.onshut?.();
  // whoever goes by the keyboard is again where the question came from
  if (w.contains(document.activeElement) || document.activeElement === document.body) w.from?.isConnected && w.from !== document.body && w.from.focus({ preventScroll: true });
  mv($(".shade", w), [{ opacity: 1 }, { opacity: 0 }], 220, 0, "linear", { fill: "forwards" });
  mv($(".sheet", w), [{ transform: "none" }, { transform: "translateY(105%)" }], 240, 0, "ease-in", { fill: "forwards" });
  after(calm() ? 0 : 230, () => w.remove());
};
/** What can't be taken back is asked first: what happens in a line, and the red button says the thing itself. */
const sure = (title, line, verb, act, on) => sheet(`<div class="sb sure"><i class="grip"></i><h2>${title}</h2><p class="quiet">${line}</p><div class="two">${button(verb, { b: 1, red: 1, do: act, on })}${button("Stay", { b: 1, do: "shut" })}</div></div>`);
const question = (title, words, body, picture, inks) => {
  const w = sheet(`${one(picture, inks, 150, { cell: 4, fit: 1.05 })}<div class="sb"><h2>${title}</h2><p class="quiet">${words}</p>${body}</div>`);
  develop($("canvas", w), 160, 700);
  return w;
};
const wrong = (e, again) => (e.away ? null : say("refused", { ...MSG.refused(capital(e.message || String(e))), t: capital(e.title || MSG.refused().t), ...(again ? { a: "Try again" } : {}) }, again));
/** It is done. */
const done = (t, s) => say("done", MSG.plain(t, s));
/** It is done, and can be taken back for a moment. */
const undoes = (t, then) => say("undo", MSG.undo(t), then);
/** What goes on for longer than a moment, and shows how far it is: something else may happen meanwhile. */
const LONG = /^(backup|update|restart|start|stop|wake|sleep|devbox)/;
/** What is said of a copied secret, by whether the page may take it away again. */
const CLIP = { true: "It is gone from the clipboard in a minute.", false: "It stays on the clipboard until you copy something else." };
/** What only some pages need is fetched when it is needed, once: where that failed, it is tried again. */
const parts = {};
const part = (name) =>
  (parts[name] ??= import(name).catch(() => {
    delete parts[name];
    throw new Error(navigator.onLine === false ? "There is no signal. Try again when there is." : "It could not be loaded. Try again.");
  }));
/** Who gets in, the lock and the window of a risky action: fetched when one of them is needed. */
let gating = null, gates = null;
const gate = () =>
  (gating ??= part("./gate.js").then((m) => (gates = m.make({ ui, source, data, keep, kept, sheet, shut, start, wide: () => computer.matches }))).catch((e) => {
    gating = null;
    throw e;
  }));
/** Ask for the passcode, or a passkey: `run(proof)` does what is asked, in the same window. */
export const prove = async (title, line, purpose, run, stay, meanwhile) => {
  try {
    return await (await gate()).asks({ title, line, purpose, run, stay, meanwhile });
  } catch (e) {
    // called off: its button waits for nothing
    if (e.closed) settled = true;
    throw e;
  }
};
/** What a passkey is asked for: this act, about this one thing. moi works it out the same way. */
const purpose = (what, about) => {
  const on = [about.id ?? about.grant ?? about.code ?? "", ...(about.hours ? [about.hours] : [])].join(":");
  return on ? `${what}:${on}` : what;
};
/** Do something on the server; where it is risky, once the passcode or a passkey said that it is you. Nothing is
 * kept for later: what can't be sent is not done. */
let settled = false;
/** A button and what it is about, as the server's state names what is at work: `apps stop:jellyfin`. */
const named = (what, about) => [what, about.id ?? about.app ?? about.grant ?? about.code ?? about.device].filter((x) => x != null).join(":");
/** What the page knows: up to which of the server's turns, since the server is this one, and what went wrong. */
let turn = 0, epoch = 0;
const heard = [], failed = new Set();
const hears = (t) => {
  if (t != null) turn = t;
  heard.splice(0).forEach((ok) => ok());
};
/** An answer is no end: it is done when the page has a state that holds it, in which the button is no longer at work. */
const ended = async (key, until) => {
  const since = epoch;
  while (D && !ui.away && !ui.stopped && ((until > turn && since === epoch) || D.doing?.includes(key))) await new Promise((ok) => heard.push(ok));
  return !failed.delete(key);
};
const act = async (what, about = {}, asks) => {
  if (ui.away) return null;
  try {
    const key = named(what, about);
    failed.delete(key);
    const r = (asks ? await prove(asks[0], asks[1], purpose(what, about), (proof) => source.act(what, about, proof), asks[2]) : await source.act(what, about)) || {};
    if (r.turn == null) return r;
    settled = true;
    // what went wrong was said already
    return (await ended(key, r.turn)) ? r : null;
  } catch (e) {
    if (!e.closed) {
      wrong(e, () => act(what, about, asks));
      refresh();
    }
    settled = true;
    return null;
  }
};

// ------------------------------------------------------------------ what the buttons do
const appOf = (id) => D.apps.find((a) => a.id === id);
const verbs = {
  shut: () => shut(),
  restart: (id) => sure(`Restart ${esc(appOf(id).name)}?`, `It is away for about 20 seconds.${appOf(id).busy_words && appOf(id).state === "up" ? ` ${esc(appOf(id).busy_words)}` : ""}`, "Restart it", "restart!", id),
  "restart!": (id) => (shut(), act("apps restart", { app: id })),
  stop: (id) => sure(`Stop ${esc(appOf(id).name)}?`, "It stays off, after a restart of the server too.", "Stop it", "stop!", id),
  "stop!": async (id) => {
    shut();
    const { name } = appOf(id);
    if (await act("apps stop", { app: id })) undoes(`${name} is off.`, () => act("apps start", { app: id }));
  },
  start: (id) => {
    // the offer to undo the stop has been taken
    gone("undo");
    return act("apps start", { app: id });
  },
  update: (id) => act("updates now", { app: id }),
  "update:all": async () => {
    ui.updates = now();
    if (!(await act("updates now", { all: true }))) ui.updates = null;
  },
  watch: (id) => (gone("undo"), act("monitors resume", { app: id })),
  unwatch: async (id) => (await act("monitors pause", { app: id })) && undoes(`Nobody watches ${appOf(id).name}.`, () => act("monitors resume", { app: id })),
  mute: (id) => question(`Mute ${esc(appOf(id).name)} for how long?`, "It still shows as down. It only stops ringing.", `<div class="list over">${[["1 hour", "1h"], ["Until tomorrow, 08:00", "morning"], ["Until it is up again", "up"]].map(([t, k]) => button(t, { b: 1, do: `mute:${k}`, on: id })).join("")}</div>`, "bell", "b"),
  ...Object.fromEntries(["1h", "morning", "up"].map((k) => [`mute:${k}`, async (id) => {
    const c = $(".over-page canvas", view);
    if (c) lift(put(c, { v: GHOST }) ?? c, { v: "b" });
    const done = act("monitors mute", { app: id, for: k });
    await pause(calm() ? 0 : 750);
    shut();
    if (await done) undoes(`${appOf(id).name} doesn't ring for now.`, () => act("monitors mute", { app: id, for: "off" }));
  }])),
  ring: (id) => (gone("undo"), act("monitors mute", { app: id, for: "off" })),
  "answer:yes": (id) => {
    const n = D.needs.find((x) => x.id === id);
    return act("answer", { id, yes: true }, n.asks && [`${esc(n.asks)}?`, "moi keeps a copy, and Logs can undo it. Your passcode is the yes."]);
  },
  "answer:no": (id) => act("answer", { id, yes: false }),
  // all of a change: how it was, how it is, and why
  change: (id) => {
    ui.change = ui.change === id ? null : id;
    refresh();
    mv($(".unfold", view), [{ clipPath: "inset(0 0 100% 0)", opacity: 0 }, { clipPath: "inset(0 0 0 0)", opacity: 1 }], 320, 0, SPRING);
  },
  "terminal:again": () => openTerminal(),
  terminal: (command) => {
    ui.typed = command;
    return go("/terminal");
  },
  // the MCP server
  "end:grant": (id) => act("mcp revoke", { grant: id }),
  "end:writes": (id) => endWindow(id, "write"),
  "end:root": (id) => endWindow(id, "root"),
  more: (id) => act("window more", { grant: id }, ["One hour more?", "It writes without asking until then."]),
  root: async (id) => {
    const hours = [1, 4, 12][ui.choice.root], g = D.mcp.grants.find((x) => x.id === id);
    if (await act("window root", { grant: id, hours }, [`Root for ${plural(hours, "hour", "hours")}?`, `${esc(g.name)} runs commands as root on this server, without asking.`])) go(`/mcp-sessions/${id}/root`);
  },
  // the server
  backup: async () => {
    if (at.name !== "backups") await go("/server/backups");
    return act("backup");
  },
  show: async (id) => {
    const s = D.secrets.list.find((x) => x.id === id);
    const r = await act("secret show", { id }, [`Show ${esc(s.name)}'s secret?`, "For half a minute, on this screen."]);
    if (r) shown(id, r.value);
  },
  hide: () => hidden(true),
  "copy:secret": async () => {
    const v = ui.shown?.value;
    if (!v) return;
    await copy(v);
    // Safari lets a page change the clipboard only while a finger presses something
    const may = await navigator.permissions?.query({ name: "clipboard-write" }).catch(() => null);
    done("Copied.", CLIP[may?.state === "granted"]);
    if (may?.state === "granted") setTimeout(async () => ((await navigator.clipboard.readText().catch(() => v)) === v ? navigator.clipboard.writeText("").catch(() => {}) : null), 60000);
  },
  "copy:address": async () => {
    await copy(D.mcp.address);
    done("Copied.", "Add it as a connector in Claude or ChatGPT.");
  },
  copy: async (what, b) => {
    await copy(ui.token[what]);
    done("Copied.");
    mv($(".copy", b), [{ scale: "1" }, { scale: "1.35" }, { scale: "1" }], 360, 0, POP);
  },
  save: async (id) => {
    const here = view, f = $("input[type=password]", view), e = $("[data-error]", view), value = f?.value.trim();
    if (!f) return;
    if (!value) {
      e.textContent = "Type or paste the new one first.";
      return f.focus();
    }
    e.textContent = "";
    const s = D.secrets.list.find((x) => x.id === id);
    try {
      await prove(`Replace ${esc(s.name)}'s secret?`, "moi tries the new one first. The old one stays until it works.", `secret set:${id}`, (proof) => source.act("secret set", { id, value }, proof), "Not yet", "moi tries the new one.");
    } catch (x) {
      if (!x.closed) e.textContent = x.message;
      return x.closed || no(big(view)[0], () => rest(big(view)[0]));
    }
    if (here !== view) return;
    f.value = "";
    seal(big(view)[0]);
    await pause(calm() ? 0 : 1500);
    if (here !== view) return;
    ui.saved = id;
    refresh();
    await pause(1000);
    if (here === view) go("/server/secrets");
  },
  undo: (code) => {
    const c = D.logs.changes?.find((x) => x.undo === code);
    return act("undo", { code }, ["Take it back?", `${c ? `${esc(c.what)}. ` : ""}It will be as it was before.`]);
  },
  earlier: () => act("log earlier"),
  wake: () => act("devbox wake"),
  sleep: () => act("devbox sleep"),
  "devbox:update": () => act("devbox update"),
  // approvals
  denying: () => ((ui.denying = ui.approval.id), slide(1)),
  undeny: () => ((ui.reason = { id: ui.approval.id, says: $("textarea[name=reason]", view)?.value || "" }), (ui.denying = null), slide(-1)),
  deny: async (id) => {
    const reason = $("textarea[name=reason]", view)?.value.trim() || "";
    try {
      await source.act("deny", { id, reason });
      ui.denying = ui.reason = null;
    } catch (e) {
      wrong(e);
    }
    ask(id);
  },
  approve: async (id) => {
    const secrets = {};
    for (const f of $$("input[name^='secret:']", view)) {
      if (!f.value.trim()) return f.focus();
      secrets[f.name.slice(7)] = f.value.trim();
    }
    const hours = [0, 1, 4, 12][ui.choice.window || 0];
    try {
      const { who, shown } = ui.approval, changes = ui.approval.changes?.filter((c) => !c.dropped);
      await prove("Approve it?", `${esc(who)} asked: ${changes?.length ? plural(changes.length, "change", "changes") : "one command, as root"}${hours ? `, then to write without asking for ${plural(hours, "hour", "hours")}` : ""}.`, `approve:${id}`, (proof) => source.act("approve", { id, shown, hours, secrets }, proof), "Not yet");
      ui.choice.window = 0;
    } catch (e) {
      // called off: what was chosen stays as it is
      if (e.closed) return;
      wrong(e);
      ui.choice.window = 0;
    }
    ask(id);
  },
  // this device
  "offer:yes": async () => {
    const e = $(".tells", view);
    try {
      // the passcode was typed a moment ago: it says that it is you
      await source.key(ui.chosen ? { passcode: ui.chosen } : undefined);
      if (ui.setup) ui.setup.key = true;
      after(0, offered);
    } catch (x) {
      if (!x.closed && e) e.textContent = capital(x.message);
    }
  },
  "offer:no": () => offered(),
  "setup:ring": async () => {
    // the bell rings until the test is there
    const rings = () => (ring(big(view)[0]), (bell = after(1500, rings)));
    let bell = after(400, rings);
    try {
      ui.setup.rang = await source.rings();
      ui.setup.step = 4;
      show(at);
      big(view).forEach((c, i) => ring(c, 900 + i * 130));
    } catch (e) {
      ui.setup.refused = e.message;
      show(at, { still: true });
    } finally {
      bell();
    }
  },
  "setup:later": () => ((ui.setup.step = 4), (ui.setup.rang = 0), show(at)),
  "setup:done": () => {
    keep("set", "1");
    go("/", { replace: true });
  },
  signout: () => sure("Sign out here?", `What moi keeps on this ${ui.device} is deleted.`, "Sign out", "signout!"),
  "signout!": () => (shut(), leaves(false)),
  "signout:all": () => sure("Sign out everywhere?", "Every browser asks for the passcode again, this one too. Tokens go on working.", "Sign out", "signout:all!"),
  "signout:all!": () => (shut(), leaves(true)),
  "device:out": (id) => sure(`Sign out ${esc(D.settings.devices.find((d) => d.id === id).name)}?`, "It asks for the passcode again, and rings no more.", "Sign out", "device:out!", id),
  "device:out!": (id) => (shut(), act("device out", { id })),
  "token:make": async () => {
    const f = $("#new-token", view), name = f.value.trim() || "iPhone app";
    const made = await act("token make", { name }, [`A token for “${esc(name)}”?`, "Whoever has it can do what you can do in the app."]);
    if (!made) return;
    ui.token = { name, address: made.address, token: made.token };
    f.value = "";
    refresh();
    const card = $(".made", view);
    card?.scrollIntoView({ block: "center", behavior: calm() ? "auto" : "smooth" });
  },
  "token:stop": (id) => sure(`Stop “${esc(D.settings.tokens.find((t) => t.id === id).name)}”?`, "Whatever uses it is shut out at once. This can't be undone.", "Stop it", "token:stop!", id),
  "token:stop!": async (id) => {
    shut();
    const t = D.settings.tokens.find((x) => x.id === id);
    if ((await act("token stop", { id })) && t.starts && ui.token?.token.startsWith(t.starts)) ui.token = null;
  },
  night: () => {
    const on = !night(), root = document.documentElement.classList;
    // as the device has it, it follows the device again
    const own = matchMedia("(prefers-color-scheme: dark)").matches === on;
    keep("night", own ? null : on ? "on" : "off");
    root.toggle("dark", !own && on);
    root.toggle("light", !own && !on);
    edges(own ? null : on);
    redraw();
    refresh();
  },
  lock: async () => soon(ui.after == null ? 300 : null),
  "push:on": async () => {
    try {
      const s = await source.rings();
      done("It rang.", `The test arrived in ${s.toFixed(1)} s.`);
    } catch (e) {
      wrong(Object.assign(e, { title: "it can't ring yet" }));
    }
  },
  "push:off": async () => {
    try {
      await source.hush();
      done("Notifications are off here.");
    } catch (e) {
      wrong(e);
    }
  },
  "push:down": () => act("push down", { on: !D.settings.rings_down }),
  "push:test": async (id) => (await act("app devices test", { device: id })) && done("The test is on its way.", `${D.settings.ringing.find((d) => d.id === id)?.name || "It"} rings in a moment.`),
  link,
  "link:revoke": (id) => {
    gone("undo");
    return act("context share revoke", { id });
  },
  "link:new": () => sure("Make a new address?", "The one you have never shows anything again, wherever it was pasted.", "New address", "link:new!"),
  "link:new!": async () => (shut(), gone("undo"), (await act("context share new-address")) && done("A new address.", "It is closed until you copy it.")),
  "passkey:add": async () => {
    try {
      await prove("Add a passkey?", "Your passcode first. Then this device asks for your face or your finger.", "add", (proof) => source.key(proof), "Not now");
      done("Added.", `Your passcode goes on working too.`);
    } catch (e) {
      if (!e.closed) wrong(e);
    }
  },
  "passkey:remove": (id) => act("passkey remove", { id }, [`Remove “${esc(D.settings.passkeys.find((k) => k.id === id).name)}”?`, "Whoever came in with it is signed out."]),
  demo: () => source.demo(),
  "grant:level": (i) => {
    ui.grant.level = +i;
    ui.grant.until = ui.grant.first[+i];
    refresh();
  },
  "grant:no": () => source.grant(null),
  "grant:yes": async () => {
    ui.grant.name = $("input[name=name]", view).value.trim() || ui.grant.name;
    const g = { level: ["read", "plan", "write", "exec"][ui.grant.level], days: ui.grant.days[ui.grant.until], name: ui.grant.name };
    try {
      await prove(`Let ${esc(ui.grant.app)} in?`, `It may ${["look", "look and plan", "change things", "run commands as root, each with your yes"][ui.grant.level]}, for ${plural(g.days, "day", "days")}.`, `grant:${ui.grant.client}`, (proof) => source.grant(g, proof), "Not yet").then((r) => r?.go && (location.assign(r.go), new Promise(() => {})));
    } catch (e) {
      if (!e.closed) wrong(e);
    }
  },
  again: () => source.again(),
  reload: () => (location.reload(), new Promise(() => {})),
  "broke:again": () => ((ui.broke = null), show(at)),
};
/** The page's words change for others of the same page: they slide, the prints stay or turn. */
const slide = (side) => {
  refresh();
  mv($(".body", view), [{ opacity: 0, transform: `translateX(${18 * side}px)` }, { opacity: 1, transform: "none" }], 450);
  const s = scroller();
  if (s) s.scrollTop = 0;
};
const endWindow = async (id, kind) => {
  // on its own page the window goes with its picture, and only then the page: the server may say first that it is over
  const own = at.name === "root" || at.name === "writes" ? view : null;
  leaving = own;
  const over = await act("window end", { grant: id, kind });
  if (over && own && own === view) {
    lifted(big(own)[0], [0.5, 1.2]);
    await pause(calm() ? 0 : 640);
  }
  leaving = null;
  if (own && own === view) over ? go("/mcp-sessions") : refresh();
};
const copy = async (words) => {
  try {
    await navigator.clipboard.writeText(words);
  } catch {
    const f = document.createElement("textarea");
    f.value = words;
    f.className = "off-page";
    document.body.append(f);
    f.select();
    document.execCommand("copy");
    f.remove();
  }
};
/** The context link: dots fly into the icon, it becomes a tick, a note slides up. */
async function link(_, b) {
  const made = source.act("context share", {}).catch((e) => (wrong(e), null));
  // Safari copies only what it was given while the finger was down, so it gets the promise
  if (navigator.clipboard?.write && window.ClipboardItem) navigator.clipboard.write([new ClipboardItem({ "text/plain": made.then((r) => (r ? new Blob([r.link], { type: "text/plain" }) : Promise.reject(new Error("no link")))) })]).catch(() => made.then((r) => r && copy(r.link)));
  else made.then((r) => r && copy(r.link));
  const r = b.querySelector(".icon").getBoundingClientRect(), p = stage.getBoundingClientRect(), X = r.left - p.left + 9, Y = r.top - p.top + 9;
  if (!calm())
    for (let i = 0; i < 18; i++) {
      const e = document.createElement("i");
      e.className = "fly";
      stage.append(e);
      const x = 20 + Math.random() * Math.min(350, p.width - 40), y = 110 + Math.random() * 300;
      mv(e, [{ transform: `translate(${x}px,${y}px) scale(0)` }, { transform: `translate(${x}px,${y}px) scale(1)`, offset: 0.25 }, { transform: `translate(${X}px,${Y}px) scale(.3)` }], 620, i * 14, "cubic-bezier(.5,0,.3,1)", { fill: "both" }).onfinish = () => e.remove();
    }
  const l = await made;
  await pause(calm() ? 0 : 700);
  if (!l) return;
  const mark = b.querySelector(".icon");
  mark.outerHTML = icon("tick");
  mv(b.querySelector(".line"), [{ strokeDasharray: 30, strokeDashoffset: 30 }, { strokeDasharray: 30, strokeDashoffset: 0 }], 320);
  say("undo", { ...MSG.undo("Copied: the context link, open for an hour."), a: "End it" }, async () => (await act("context share revoke", { id: l.id })) && done("Ended.", "The link shows nothing until you copy it again."));
  after(2900, () => {
    if (!b.isConnected) return;
    b.querySelector(".icon").outerHTML = icon("link");
    mv(b.querySelector(".icon"), [{ opacity: 0 }, { opacity: 1 }], 220);
  });
}
/** A secret is shown for 30 seconds: its dots turn into letters, a line of dots counts, the letters turn back. */
const shown = (id, value) => {
  ui.shown = { id, value };
  refresh();
  const card = $(".shown", view), f = $(".value", card), dots = $$(".left circle", card), said = $(".left span", card);
  card.scrollIntoView({ block: "center" });
  f.textContent = "•".repeat(value.length);
  [...value].forEach((_, i) => later(250 + i * 45, () => ui.shown && (f.textContent = value.slice(0, i + 1) + "•".repeat(value.length - i - 1))));
  if (calm()) f.textContent = value;
  let s = 30;
  const tick = () => {
    if (!ui.shown || !card.isConnected) return;
    said.textContent = `hides in ${--s} s`;
    const k = Math.round((s / 30) * dots.length);
    dots.forEach((c, i) => {
      if (i >= k && c.getAttribute("r") !== "0.9") {
        mv(c, [{ scale: "4" }, { scale: "1" }], 300);
        c.setAttribute("r", 0.9);
      }
      c.classList.toggle("lit", i === k - 1);
    });
    if (s <= 0) return hidden(true);
    ui.counting = setTimeout(tick, 1000);
  };
  clearTimeout(ui.counting);
  ui.counting = setTimeout(tick, 1000);
};
const hidden = async (plays) => {
  if (!ui.shown) return;
  clearTimeout(ui.counting);
  const f = $(".shown .value", view), n = ui.shown.value.length;
  ui.shown = null;
  if (plays && f && !calm()) {
    for (let i = 0; i < n; i++) later(i * 14, () => (f.textContent = "•".repeat(i + 1) + f.textContent.slice(i + 1)));
    await pause(Math.max(420, n * 14 + 60));
  }
  if (plays) refresh();
};
addEventListener("visibilitychange", () => document.hidden && hidden(false));
// back from another page, as the browser kept this one: what led there is over
addEventListener("pageshow", (e) => e.persisted && (doing.clear(), marks()));

// ------------------------------------------------------------------ approvals, windows
/** Get an approval, and show what became of it: one at a time, or an answer from before the last one could
 * come after it and stay. */
const ask = (id) => {
  if (asks.id === id) {
    asks.again = true;
    return asks.done;
  }
  const mine = (asks = { id, again: true });
  mine.done = (async () => {
    while (mine.again && asks === mine) {
      mine.again = false;
      await asked(id);
    }
    if (asks === mine) asks = {};
  })();
  return mine.done;
};
let asks = {};
const asked = async (id) => {
  let a;
  try {
    a = await source.approval(id);
  } catch (e) {
    if (e.signin) return;
    a = { id, state: "missing" };
  }
  if (at?.name !== "approval" || at.arg !== id) {
    ui.approval = a;
    return;
  }
  const was = ui.approval?.id === id ? ui.approval.state : null;
  if (was === a.state) {
    ui.approval = a;
    return refresh();
  }
  const cards = big(view), before = cards.map(shows);
  if (was === "applying" && a.state === "done") {
    // its last change gets its inks first
    ui.approval = { ...a, state: "applying", changes: a.changes.map((c) => ({ ...c, made: true })) };
    refresh();
    await pause(calm() ? 0 : 1300);
    if (at?.arg !== id) return;
  }
  ui.approval = a;
  if (!was || was === "waits" || ["done", "denied", "expired", "failed", "ended"].includes(a.state)) return show(at, { from: before });
  refresh();
};
const feed = async (grant, kind, anew) => {
  // another window's commands are not this one's
  if (anew) ui.feed = null;
  ui.feed = await source.feed(grant, kind === "root" ? "root" : "write").catch(() => []);
};

// ------------------------------------------------------------------ this device
/** The pages with the keypad: gate.js draws them on the place the page has for it. */
let keypad = null;
const mounts = async (v) => {
  const el = $(".gate", view), here = view, wide = computer.matches, g = await gate();
  if (here !== view) return;
  keypad?.close();
  if (v.gate === "signin") keypad = g.signin(el, wide);
  if (v.gate === "setup")
    keypad = g.first(el, at.arg, wide, async (typed) => {
      ui.chosen = typed;
      keep("set", "1");
      ui.there = await source.instance().catch(() => ui.there);
      return show(find("/passkey"));
    });
  if (v.gate === "another") {
    const has = !!D.settings.passcode, then = () => (go("/settings/passcode", { replace: true }), done("Done.", has ? "The passcode before it no longer opens moi." : "It opens moi on every device."));
    keypad = g.another(el, wide, { then, not: ["Not now", () => (keep("asked", "1"), go(history.state?.n > 1 ? "/settings/passcode" : "/"))], proof: has ? null : async () => (await source.prove("passcode"))() });
  }
};
/** What comes after the offer of a passkey: the phone rings, the first time; else moi. */
const offered = () => {
  ui.chosen = null;
  if (ui.setup?.first) {
    ui.setup.step = 3;
    return show(find(`/setup/${ui.setup.code}`));
  }
  return start("/");
};
const soon = async (s) => {
  try {
    await (await gate()).lockAfter(s);
    ui.after = s;
  } catch (e) {
    if (!e.closed) wrong(e);
  }
  refresh();
};
/** What moi keeps on this device is about the server: it goes with the sign-in. */
const forget = () => {
  D = null;
  hears();
  ui.token = ui.shown = ui.chosen = null;
  ui.after = null;
  for (const name of ["state", "lock", "seen", "asked"]) keep(name, null);
};
/** How the page that asks looks is known here already: nobody waits for the server to say it again. */
const asksAs = () => {
  const s = D?.settings;
  if (s?.passkeys) ui.there = { ...ui.there, passkeys: s.passkeys.length > 0, passcode: s.passcode ? { wait_until: null, ...ui.there?.passcode, digits: s.passcode.digits } : null };
};
/** Signed out, here or everywhere: this device is empty at once, and the server is told when there is a way to it. */
const leaves = async (everywhere) => {
  asksAs();
  forget();
  quiet();
  keep("left", everywhere ? "all" : "here");
  source.signout(everywhere).then(() => keep("left", null), () => {});
  go("/signin", { replace: true });
};
/** The server ended it: another device signed this one out, or it was not used for too long. */
export const out = async () => {
  asksAs();
  forget();
  if (!ui.there) ui.there = await source.instance().catch(() => ui.there);
  const to = at?.path;
  await go(`/signin${to && to !== "/" ? `?then=${encodeURIComponent(to)}` : ""}`, { replace: true });
  say("out", MSG.out());
};

// ------------------------------------------------------------------ the terminal
let left = 0;
/** Terminal asks for the passkey when it is opened, and after 15 minutes away. */
const unlock = async () => {
  if (ui.unlocked && now() - left < (D?.terminal_lock ?? 900)) return true;
  try {
    const why = ui.unlocked ? `You were away for more than ${roughly(D?.terminal_lock ?? 900).replace(" min", " minutes")}.` : "It is the server's own shell.";
    await prove("Open Terminal?", why, "terminal", (proof) => source.unlock(proof), "Not now");
    ui.unlocked = true;
    return true;
  } catch (e) {
    if (!e.closed) wrong(e);
    return false;
  }
};
const openTerminal = async () => {
  const here = view, screen = $(".screen", view);
  screen.innerHTML = coming("Opening the shell", 2, 24);
  let shell;
  try {
    const { Terminal } = await part("./terminal.js");
    shell = await source.shell();
    if (here !== view) return shell.close();
    screen.replaceChildren();
    term = new Terminal(screen, $(".keys", view), shell, { wide: computer.matches, locked });
  } catch (e) {
    shell?.close();
    if (here !== view) return;
    if (e.locked) return locked();
    screen.innerHTML = `<div class="closed"><b>Terminal did not open</b><span>${esc(capital(e.message || String(e)))}</span>${button("Try again", { do: "terminal:again" })}</div>`;
    return;
  }
  if (ui.typed) term.types(ui.typed);
  ui.typed = null;
  mv($(".screen", view), [{ filter: "blur(5px)", opacity: 0.5 }, { filter: "blur(0)", opacity: 1 }], 420);
};
/** The pass is over, or moi-terminal started again: the passkey opens another, on the same page. */
const locked = async () => {
  const here = view;
  closeTerminal();
  ui.unlocked = false;
  if (!(await unlock())) return here === view && go("/", { replace: true });
  if (here === view) await openTerminal();
};
const closeTerminal = () => {
  if (!term) return;
  left = now();
  term.close();
  term = null;
};

// ------------------------------------------------------------------ taps and keys
/** What was pressed and is not done yet. Pressed again it is not done again; after a moment its button says
 * that it is on its way, until the page shows what came of it. */
const doing = new Map();
const waiting = [];
let states = 0;
/** What a message said is new. */
const told = new Set();
const verbOf = (b) => b.dataset.do.replace(/!$|:(1h|morning|up)$/, "");
const keyOf = (b) => `${verbOf(b)} ${b.dataset.on || ""}`;
/** What the server calls what a button does: it is at work on every device, also where the page came later. */
const CALLED = { restart: "apps restart", stop: "apps stop", start: "apps start", update: "updates now", "update:all": "updates now", watch: "monitors resume", unwatch: "monitors pause", mute: "monitors mute", ring: "monitors mute", "answer:yes": "answer", "answer:no": "answer", "end:grant": "mcp revoke", "end:writes": "window end", "end:root": "window end", more: "window more", root: "window root", backup: "backup", undo: "undo", earlier: "log earlier", wake: "devbox wake", sleep: "devbox sleep", "devbox:update": "devbox update", "device:out": "device out", "token:stop": "token stop", "passkey:remove": "passkey remove", "link:revoke": "context share revoke", "link:new": "context share new-address", link: "context share", "push:test": "app devices test" };
const works = (b) => {
  const what = CALLED[verbOf(b)];
  return !!what && !!D?.doing?.includes([what, b.dataset.on].filter(Boolean).join(":"));
};
/** What can't be done while another is at work: one app is restarted or updated, not both; the devbox wakes or sleeps. */
const APART = [["apps restart", "apps stop", "apps start", "updates now"], ["devbox wake", "devbox sleep", "devbox update"]];
const inWay = (b) => {
  const what = CALLED[verbOf(b)], on = b.dataset.on, apart = APART.find((all) => all.includes(what));
  if (!apart) return false;
  const here = [...doing.keys()].map((k) => k.split(" ")).map(([verb, of]) => [CALLED[verb], of || undefined]);
  const there = (D?.doing ?? []).map((k) => [k.split(":")[0], k.slice(k.indexOf(":") + 1 || k.length) || undefined]);
  // to update all of them is to update each
  return [...here, ...there].some(([w, of]) => apart.includes(w) && (of === on || (w === what && what === "updates now" && (!of || !on))));
};
const marks = () => {
  // a button that became another one, which does nothing by itself, is on its way to nothing
  // (a message's button, a passkey's and one of a window that asks look after themselves)
  $$("button[aria-busy]:not([data-do], [data-pad], .do, .use, .asks *)", document.body).forEach((b) => b.removeAttribute("aria-busy"));
  for (const b of $$("button[data-do]", document.body)) {
    const on = doing.get(keyOf(b)) === "shown" || works(b);
    if ((ui.away && !OWN.has(b.dataset.do)) || on || inWay(b)) b.setAttribute("aria-disabled", "true");
    else if (b.getAttribute("aria-disabled")) b.removeAttribute("aria-disabled");
    if (on !== b.hasAttribute("aria-busy")) on ? b.setAttribute("aria-busy", "true") : b.removeAttribute("aria-busy");
  }
};
/** What works with no signal: whatever is this device's own. */
const OWN = new Set(["shut", "again", "reload", "broke:again", "change", "hide", "night", "lock", "demo", "copy:address", "signout", "signout!", "undeny"]);
let did = -9999;
const does = async (b) => {
  if (ui.away && !OWN.has(b.dataset.do)) return;
  did = performance.now();
  const k = keyOf(b), before = states;
  if (doing.has(k) || works(b) || inWay(b)) return;
  const going = verbs[b.dataset.do]?.(b.dataset.on, b);
  if (!going?.then) return;
  doing.set(k, "");
  settled = false;
  const shows = setTimeout(() => (doing.set(k, "shown"), marks()), 120);
  try {
    await going;
    // it is done when the page has it: the state that tells of it is a moment behind the answer
    if (states === before && !settled) await Promise.race([new Promise((ok) => waiting.push(ok)), pause(1200)]);
  } finally {
    clearTimeout(shows);
    doing.delete(k);
    marks();
  }
};
let goes = null;
const goesTo = async (to, how, b) => {
  if (goes === to) return;
  goes = to;
  const here = view, shows = setTimeout(() => here === view && !$(".over-page", view) && b?.classList.add("going"), 120);
  try {
    await go(to, how);
  } finally {
    clearTimeout(shows);
    b?.classList.remove("going");
    if (goes === to) goes = null;
  }
};
// a finger that goes down is seen at once: Safari shows it only where somebody listens
document.addEventListener("touchstart", () => {}, { passive: true });
stage.addEventListener("click", (e) => tapped(e));
stage.addEventListener("change", async (e) => {
  const l = e.target;
  if (l.dataset?.pick !== "soon") return;
  await soon(l.value === "null" ? null : +l.value);
  // where it was called off, the list says again what holds
  l.value = String(ui.after ?? null);
});
rail.addEventListener("click", (e) => tapped(e));
/** What was tapped last, where and when. */
let tap = null;
const tapped = (e) => {
  if (e.target.matches(".art canvas[data-p],.sheet>canvas")) return touch(e.target);
  const b = e.target.closest("button,[data-go],[data-do]");
  if (!b || b.disabled) return;
  // the second half of a double tap is for what was there, not for what came into its place
  const is = [b.dataset.do, b.dataset.on, b.dataset.go].join(" "), was = tap;
  if (e.detail) tap = { is, x: e.clientX, y: e.clientY, at: performance.now() };
  if (e.detail && was && was.is !== is && tap.at - was.at < 350 && Math.hypot(tap.x - was.x, tap.y - was.y) < 24) return void (tap = { ...was, at: tap.at });
  // what is at work, or in the way of what is, gives no sign of having been pressed
  if (b.getAttribute("aria-disabled") && !ui.away) return;
  if (b.matches("button")) mv(b, [{ scale: ".95" }, { scale: "1" }], 220);
  const pick = b.parentElement?.dataset.choice;
  if (pick) return choose(pick, $$("button", b.parentElement).indexOf(b));
  if (b.dataset.do) return does(b);
  const to = b.dataset.go;
  if (!to) return;
  const picture = b.matches(".hub,.app") && $("canvas", b);
  goesTo(to, picture ? { rect: picture.getBoundingClientRect() } : b.matches(".back") ? { scroll: places.get(to) } : {}, b);
};
/** The other half of a page: what it lists slides in as one, and what both have stays where it is. */
const turned = (side) => {
  const s = scroller();
  refresh({ whole: true });
  const pick = $(".body .choice", view), then = pick?.closest(".head") || pick;
  for (let e = then?.nextElementSibling; e; e = e.nextElementSibling) mv(e, [{ opacity: 0, transform: `translateX(${14 * side}px)` }, { opacity: 1, transform: "none" }], 240);
  if (s) s.scrollTop = Math.min(s.scrollTop, 0);
};
const choose = (name, i) => {
  if ((ui.grant && name in ui.grant ? ui.grant[name] : ui.choice[name]) === i) return;
  if (["server", "until"].includes(name)) ui.grant[name] = i;
  else ui.choice[name] = i;
  if (name === "mcp" || name === "logs") turned(i ? 1 : -1);
  else refresh();
};
/** While a window asks, Tab goes round in it. */
const turnsIn = (e) => {
  const s = $$(".over-page", view).find((w) => !w.shut)?.querySelector(".sheet");
  if (!s) return;
  const all = $$("button,a[href],input,select,textarea", s).filter((x) => !x.disabled && x.getClientRects().length), i = all.indexOf(document.activeElement), to = i + (e.shiftKey ? -1 : 1);
  if (!all.length || (i >= 0 && to >= 0 && to < all.length)) return;
  e.preventDefault();
  all.at(e.shiftKey ? -1 : 0).focus();
};
addEventListener("keydown", (e) => {
  if (e.key === "Escape") return shut();
  if (e.key === "Tab") return turnsIn(e);
  if ((e.key === "Enter" || e.key === " ") && e.target.matches?.('[role="link"], [role="button"]')) {
    e.preventDefault();
    e.target.click();
  }
});

// ------------------------------------------------------------------ what the server says
/** The number on the app's icon, and the small icon in a browser's tab. */
const icons = () => {
  const n = needs();
  if (navigator.setAppBadge) (n ? navigator.setAppBadge(n) : navigator.clearAppBadge()).catch(() => {});
};
/** Something is not as it was: what this page shows beyond the state is asked for again. */
export const moved = (t) => {
  hears(t);
  if (at?.name === "approval") ask(at.arg);
  if (["root", "writes"].includes(at?.name)) feed(at.arg, at.name).then(() => refresh());
};
/** The server's state came: the page changes where it differs. */
export const take = (state, t) => {
  states++;
  waiting.splice(0).forEach((ok) => ok());
  const before = D, was = ui.away;
  D = state;
  // between two apps of an update of all nothing is under way for a moment
  if (ui.updates && D.apps.some((a) => a.state === "updating")) ui.updates = now();
  else if (ui.updates && now() - ui.updates > 5) ui.updates = null;
  skew = 0;
  hears(t);
  remembers();
  gates?.learns(D.settings.passcode);
  if (was) {
    ui.away = null;
    document.documentElement.classList.remove("away");
    ["off", "server"].forEach(gone);
    say("back", MSG.back());
  }
  if (ui.lost) {
    // it did not answer when it was opened: now the page that was asked for
    const { to, view: w } = ui.lost;
    ui.lost = null;
    // its inks slide back together, and the page is there
    const c = $("canvas", w), then = () => ((leaving = null), start(to));
    leaving = w;
    return void (c ? back(c, then) : then());
  }
  if (ui.stopped) {
    ui.stopped = false;
    return show(at);
  }
  if (!before || !at) return;
  moved(t);
  const more = D.needs.filter((n) => !before.needs.some((x) => x.id === n.id));
  // what somebody else did glows for a moment where it stands; what this device did needs no telling
  refresh({ glow: !was && ![...doing.keys()].some((k) => !LONG.test(k)) && performance.now() - did > 2500 });
  // what is at work is on no page's HTML
  marks();
  // what it told of was answered meanwhile, here or elsewhere
  more.forEach((n) => told.add(n.id));
  if (told.size && !D.needs.some((n) => told.has(n.id))) (told.clear(), gone("more"));
  if (!more.length) return;
  if (at.name === "home") later(700, () => big(view).slice(0, needs()).forEach((c, i) => D.needs[i] && more.includes(D.needs[i]) && ring(c)));
  if (at.name !== "home" || scroller()?.scrollTop > 200) say("more", MSG.more(more.length), () => (at.name === "home" ? scroller().scrollTo({ top: 0, behavior: calm() ? "auto" : "smooth" }) : go("/")));
};
/** What this device shows with no signal: how the server stood last. */
let remembered = 0;
const remembers = (now) => {
  if (!D || ui.away || ui.stopped || (!now && performance.now() - remembered < 10000)) return;
  remembered = performance.now() || 1;
  keep("state", JSON.stringify({ ...D, doing: [], seen_at: Math.floor(Date.now() / 1000) }));
};
/** Only the numbers came: every second while somebody looks. */
export const reads = (numbers) => {
  if (!D || ui.lost) return;
  D.numbers = { ...D.numbers, ...numbers };
  refresh();
};
/** Nothing answers: what was there last stays, in gray, and says how old it is. Where nothing was there yet, a
 * page of its own says it. */
export const lost = (last) => {
  const off = navigator.onLine === false, at_ = last || ui.away?.at || D?.seen_at || null;
  if (ui.lost || (ui.away && ui.away.off === off)) return;
  if (!view || !D) return nothing();
  gone(off ? "server" : "off");
  ui.away = { off, at: at_ };
  document.documentElement.classList.add("away");
  shut();
  // nobody hears any more how it ended
  hears();
  if (off) say("off", MSG.off(at_ ? `You see it as it was ${ago(now() - at_)} ago.` : ""));
  else say("server", MSG.server(), async () => {
    await source.again();
    return !!ui.away;
  });
  refresh();
  marks();
};
const ago = (s) => (s < 90 ? "a minute" : s < 3600 ? plural(Math.round(s / 60), "minute", "minutes") : s < 86400 ? plural(Math.round(s / 3600), "hour", "hours") : plural(Math.round(s / 86400), "day", "days"));
const nothing = () => {
  ui.lost ||= { to: path() + location.search };
  const off = navigator.onLine === false, w = document.createElement("section");
  w.className = "view lost";
  w.innerHTML = lay({ art: one("plug", "a", 260, { cell: 6, fit: 1, off: [22, 13], thin: 0.12 }), title: off ? "No signal" : "moi isn't answering", bare: true, sub: off ? "moi opens as soon as there is one." : `Your ${ui.device} has signal, but the server doesn't reply. If it stays off, an e-mail tells you.`, body: `${row(step("run"), "It keeps trying", "")}<div class="over wideish">${button("Try now", { b: 1, do: "again" })}</div>`, right: "" }, "");
  stage.append(w);
  view = ui.lost.view = w;
  prints(w).forEach(rest);
  const c = $("canvas", w);
  mv(w, [{ opacity: 0 }, { opacity: 1 }], 220);
  rows(w, 160);
  titles(w, 80);
  beats(w);
  develop(c);
  after(900, () => ui.lost && slip(c));
};
/** What was asked for did not work after all. */
export const trouble = (words, of) => {
  if (of) failed.add(of);
  wrong(new Error(words));
};
/** The server answers again after it was away, or this page was opened or looked at: it may be another version by
 * now. It says so, and never loads itself. */
export const here = async () => {
  // it may have started anew, and counts from the beginning
  epoch++;
  hears();
  const is = await source.instance().catch(() => null);
  if (!is) return;
  ui.there = is;
  if (is.build && is.build !== HERE.split("/").pop()) say("version", MSG.version(), () => (location.reload(), new Promise(() => {})));
};
/** moi itself has stopped, and the part that answers has not. */
export const stopped = () => {
  if (ui.stopped) return;
  ui.stopped = true;
  if (view) show(at);
};

// ------------------------------------------------------------------ moi opens
const tells = { take: (s, t) => take(s, t), moved: (t) => moved(t), reads: (n) => reads(n), lost: (l) => lost(l), stopped: () => stopped(), trouble: (w, of) => trouble(w, of), here: () => here(), out: () => out() };
/** Who is here and what the server is like, then the page that was asked for. */
export const start = async (to, how = {}) => {
  // a while without an answer: the prints turn into each other, in the middle of the page
  let film = null, over = false;
  const waits = after(320, async () => {
    const { way } = await part("./way.js");
    if (!over && !view?.isConnected) film = way(stage, computer.matches);
  });
  try {
    return await opened(to, how);
  } catch (e) {
    if (!e.away) throw e;
    ui.lost = { to };
    nothing();
    source.listen(tells);
    return view;
  } finally {
    over = true;
    waits();
    film?.();
  }
};
let early = null;
const opened = async (to, how = {}) => {
  const next = find(to.split("?")[0]);
  // the places are there on a wrong address too, for whoever is in
  if (next.name === "missing" && !D) {
    D = await (early || source.state()).catch(() => null);
    early = null;
    if (D && !D.seen_at) source.listen(tells);
    return go(to, { replace: true });
  }
  // signed out while there was no signal: the server is told before anything else
  if (kept("left")) {
    const done = await source.signout(kept("left") === "all").then(() => true, (e) => !e.away && !e.stopped);
    if (done) keep("left", null);
    else return go("/signin", { replace: true });
  }
  if (!OPEN.includes(next.name)) {
    try {
      D = await (early || source.state());
      remembers(true);
    } catch (e) {
      if (e.signin) {
        forget();
        ui.there = await source.instance().catch(() => ui.there);
        return go(`/signin${to === "/" ? "" : `?then=${encodeURIComponent(to)}`}`, { replace: true });
      }
      if (e.stopped) {
        ui.stopped = true;
        D = { pages: "all", needs: [], apps: [], mcp: { windows: [] }, settings: { passkeys: [] } };
      } else {
        const last = e.away && JSON.parse(kept("state") || "null");
        if (!last) throw e;
        // no answer: what this device saw last, in gray
        D = last;
      }
    } finally {
      early = null;
    }
    if (ui.after != null) await gate();
    gates?.learns(D.settings.passcode);
    if (D.pages === "mcp" && !["mcp", "root", "writes", "approval"].includes(next.name) && !next.path.startsWith("/settings")) return go("/mcp-sessions", { replace: true });
    source.listen(tells);
    if (D.seen_at && !ui.stopped && !ui.away) after(0, () => lost(D.seen_at));
    // whoever has only a passkey is asked once to choose a passcode too
    if (!ui.stopped && !D.seen_at && !D.settings.passcode && !kept("asked") && next.name === "home") return go("/settings/passcode/new", { replace: true });
  } else await source.before?.(next, ui);
  // a link that was used, on the device it set up: moi itself
  if (next.name === "setup" && ui.setup?.gone && ui.standalone) return start("/");
  if (next.name === "setup") Object.assign(ui.setup, { code: next.arg, first: !ui.there?.configured });
  return go(to, { replace: true, ...how });
};
/** What this device remembers, where its browser lets it. */
const store = () => (BASE ? sessionStorage : localStorage);
const keep = (name, value) => {
  try {
    value == null ? store().removeItem(`moi${BASE}:${name}`) : store().setItem(`moi${BASE}:${name}`, value);
  } catch {
    /* a private window keeps nothing */
  }
};
const kept = (name) => {
  try {
    return store().getItem(`moi${BASE}:${name}`);
  } catch {
    return null;
  }
};
/** Whether the television is switched on: when moi is started, not when a link or a tab comes back to it. */
const starts = () => {
  // an iPhone's Home Screen goes on opening the link it was set up with
  if (ui.standalone && find(path()).name === "setup" && kept("set")) history.replaceState(null, "", `${BASE}/`);
  if (path() !== "/" || find(path()).name !== "home") return false;
  try {
    if (sessionStorage.getItem(`moi${BASE}:open`)) return false;
    sessionStorage.setItem(`moi${BASE}:open`, "1");
  } catch {
    return true;
  }
  return true;
};
export const boot = async () => {
  source = await (BASE ? import("./demo.js") : import("./server.js"));
  const watched = starts() && !calm(), television = watched && opening.load(HERE).catch(() => {});
  const ready = load(`${HERE}/pictures.bin`), first = () => start(path() + location.search);
  Object.assign(ui, { night, after: JSON.parse(kept("lock") || "{}").after ?? null });
  await source.begin?.({ ui, go, start, refresh, redraw, tells, data, opens, prove, gate, part });
  // asked while the television plays, so that the page is there when it ends
  if (!kept("left") && !OPEN.includes(find(path()).name)) early = source.state();
  early?.catch(() => {});
  const there = source.instance().then((is) => ((ui.there = is), keep("there", JSON.stringify(is))), () => (ui.there = JSON.parse(kept("there") || "null")));
  if (OPEN.includes(find(path()).name)) await there;
  if (ui.after != null) {
    await ready;
    const g = await gate();
    // nothing of the server is seen before it is open
    if (g.due()) {
      await there;
      await g.lock();
    }
  }
  let page = null;
  if (!watched) {
    await ready;
    await first();
  } else {
    await Promise.all([ready, television]);
    page = opens(first);
  }
  document.documentElement.classList.add("ready");
  Promise.resolve(page).finally(() => source.begun?.());
  setInterval(() => refresh(), 1000);
  here();
  addEventListener("visibilitychange", () => (document.hidden ? remembers(true) : here()));
  // once, in Safari on an iPhone: only an app on the Home Screen rings, and opens whole. It waits as long with
  // Reduce Motion, so it is no `after`
  if (phone && !ui.standalone && !kept("home"))
{
    const tip = () => {
      if (kept("home") || ui.standalone) return;
      // only over a page that can be moved: it would lie on a keypad's or a terminal's keys
      if (!D || ui.away || document.hidden || $(".sheet, .gate, .screen, .acts", view)) return void setTimeout(tip, 5000);
      keep("home", "1");
      say("home", MSG.home());
    };
    setTimeout(tip, 20000);
  }
  // the window that asks is here before it is needed, also when the signal goes meanwhile
  setTimeout(() => gate().catch(() => {}), 3000);
  // a tap on a push while moi is open goes to its page
  navigator.serviceWorker?.addEventListener("message", (e) => e.data?.go && go(e.data.go.slice(BASE.length)));
  if ("serviceWorker" in navigator) navigator.serviceWorker.register(`${BASE}/sw.js`, { scope: `${BASE}/` }).catch(() => {});
};
/** The opening, and behind it a page. */
export const opens = async (then) => {
  await opening.load(HERE).catch(() => {});
  let page = null;
  return new Promise((ok) => opening.opens(() => ((page = then()), ok(page))));
};
boot();
export { find, night, print, list };
