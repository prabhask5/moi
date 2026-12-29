/* moi, the app: which page is shown, how it is laid out on a phone and on a computer, how one page
   becomes the next, and what every button does. ARCHITECTURE.md § The app.
   Pages are functions of what the server sends (pages.js, asking.js). Where it comes from is `source`:
   the server (server.js), or in the demo an invented one in this tab (demo.js). */
import { load, night, print, prints, rest, restAll, shows } from "./dots.js";
import { $, $$, OUT, POP, SPRING, after, back, beats, calm, develop, ink, isMoving, lift, lines, morph, mv, near, no, pause, puff, put, ring, rows, seal, slip, stop, titles, touch, types, wait } from "./moves.js";
import { Graph, again } from "./graph.js";
import { GHOST, METRICS, RANGES, button, dot, icon, list, one, row, step } from "./parts.js";
import * as pages from "./pages.js";
import * as asking from "./asking.js";
import { patch } from "./patch.js";
import { imprint, stamps } from "./stamp.js";
import * as opening from "./opening.js";
import { capital, clock, esc, plural, roughly } from "./words.js";

export const BASE = location.pathname === "/demo" || location.pathname.startsWith("/demo/") ? "/demo" : "";
const HERE = new URL(".", import.meta.url).pathname.replace(/\/$/, "");
const stage = $("#stage"), rail = $("#rail");
const computer = matchMedia("(min-width: 820px)");
const agent = navigator.userAgent, phone = /iPhone/.test(agent), pad = /iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
export const ui = {
  choice: { range: 1, mcp: 0, logs: 0, window: 0, root: 1 },
  verifier: phone ? "Face ID" : pad || /Macintosh/.test(agent) ? "Touch ID" : "your passkey",
  device: phone ? "iPhone" : pad ? "iPad" : /Macintosh/.test(agent) ? "Mac" : /Android/.test(agent) ? "phone" : "computer",
  standalone: matchMedia("(display-mode: standalone)").matches || navigator.standalone === true,
  pin: { typed: "", left: 5 },
  demo: BASE !== "",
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
  [/^\/settings\/pin$/, "pin", ""],
  [/^\/approve\/([^/]+)$/, "approval", "home"],
  [/^\/setup\/([^/]+)$/, "setup", ""],
  [/^\/signin$/, "signin", ""],
  [/^\/pin$/, "pin", ""],
  [/^\/pair$/, "pairing", ""],
  [/^\/oauth\/authorize$/, "adding", ""],
];
const VIEWS = { ...pages, ...asking };
const ORDER = ["home", "approval", "apps", "app", "terminal", "mcp", "root", "writes", "server", "metrics", "backups", "adguard", "secrets", "replace", "logs", "devbox", "settings"];
const TABS = [["home", "Home", "/"], ["apps", "Apps", "/apps"], ["terminal", "Terminal", "/terminal"], ["mcp", "MCP", "/mcp-sessions"], ["server", "Server", "/server"]];
/** The pages that need nobody signed in. */
const OPEN = ["setup", "signin", "pin", "adding"];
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
  if (v.terminal) return `${wide ? "" : bar(v)}<div class="tty" role="region" aria-label="Terminal"><div class="screen" data-own></div><div class="keys" data-own></div></div>${wide ? "" : tabs(tab)}`;
  const title = v.title ? `<h1>${v.title}</h1>` : "", sub = v.sub ? `<p class="quiet">${v.sub}</p>` : "";
  const head = v.end ? `<div class="head"><div>${title}${sub}</div>${v.end}</div>` : title || sub ? `<div class="plain-head">${title}${sub}</div>` : "";
  const acts = v.acts ? `<footer class="acts">${v.acts}</footer>` : "";
  const lead = wide && v.back?.[0] && !TABS.some(([, , go]) => go === v.back[0]) ? `<button class="back" data-go="${v.back[0]}">${icon("back")}<span>${v.back[1]}</span></button>` : "";
  const logo = wide && v.logo ? '<span class="logo big">moi</span>' : "";
  const inside = `<div class="body${v.acts ? " acting" : ""}${v.top ? " top" : ""}">${logo}${lead}${v.before || ""}${v.stamp ? `<div class="stamped">${v.stamp}</div>` : ""}${head}${v.body}${wide ? acts : ""}</div>`;
  return `<div class="scroll${v.split ? " split" : ""}${v.large ? " large" : ""}">${v.art ? `<div class="art">${v.art}</div>` : ""}${inside}</div>${wide ? "" : bar(v)}${wide ? "" : acts}${wide || v.alone || v.acts || v.bare || (v.right !== undefined && !v.tab && v.right === "") ? "" : tabs(v.tab ?? tab)}`;
};
const drawRail = () => {
  const wide = computer.matches;
  document.body.classList.toggle("alone", !!at && (OPEN.includes(at.name) || !D));
  if (!wide || !D) return rail.replaceChildren();
  const tab = at.tab, w = chip().replace(/(writes · [^<]+)/, "$1 left");
  const h = `<span class="logo">moi</span>${all() ? TABS.map(([k, t, go]) => `<button class="${k === tab ? "on" : ""}" data-go="${go}"${k === tab ? ' aria-current="page"' : ""}>${icon(k)}<span>${t}</span><em>${k === "home" && needs() ? needs() : ""}</em></button>`).join("") : `<button class="${tab === "mcp" ? "on" : ""}" data-go="/mcp-sessions">${icon("mcp")}<span>MCP</span><em>${needs() || ""}</em></button>`}<div class="grow"></div>${w}${all() ? `<button data-do="link">${icon("link")}<span>Context link</span></button>` : ""}<button class="${at.name === "settings" ? "on" : ""}" data-go="/settings">${icon("settings")}<span>Settings</span></button>`;
  if (rail.childElementCount) patch(rail, h);
  else rail.innerHTML = h;
};
const missing = () => ({ art: one("plug", GHOST, 200, { cell: 4.6 }), title: "moi has no such page", sub: "The link may be old.", body: button("To Home", { b: 1, go: "/" }), back: ["/", "Home"] });
const page = () => {
  const wide = computer.matches, cx = { D, ui, wide, now: now(), arg: at.arg };
  ui.now = cx.now;
  if (at.name === "terminal") return { terminal: true };
  if (ui.stopped && !OPEN.includes(at.name)) return stoppedPage();
  if (at.name === "home" && D.settings.none_rings && D.pages !== "mcp" && !D.boot) return pages.noPhone(cx);
  // a page of something this server does not have
  if (["metrics", "backups", "adguard", "secrets", "logs", "devbox"].includes(at.name) && !D[at.name]) return missing();
  return (VIEWS[at.name] || missing)(cx);
};
const stoppedPage = () => ({ art: one("computer", GHOST, 200, { cell: 4.6, fit: 1.02 }), title: "moi has stopped", sub: "The server runs, and so do your apps. moi itself doesn't: nothing is watched, backed up or approved.", body: `<div class="card pad"><b>Terminal still works</b><div class="field mono command">systemctl restart moi</div>${button("Open in Terminal", { b: 1, k: 1, do: "terminal", on: "sudo systemctl restart moi" })}</div>` });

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
/** Draw the page that is shown again: only what changed changes. */
export const refresh = (how) => {
  if (!view || !at || (!D && !OPEN.includes(at.name))) return;
  if (ui.lost) return;
  const v = page(), next = lay(v, at.tab);
  drawRail();
  if (next === html) return;
  html = next;
  patch(view, next, how);
  listen(view, "quiet");
  finish(v);
  marks();
  icons();
};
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
  const s = scroller();
  if (s) s.addEventListener("scroll", () => s.parentElement.classList.toggle("under-bar", s.scrollTop > 6), { passive: true });
  const i0 = ORDER.indexOf(last?.name), i1 = ORDER.indexOf(at.name), backward = i1 >= 0 && i0 > i1, P = big(view), hero = how.rect;
  if (old) {
    mv(old, hero ? [{ opacity: 1 }, { opacity: 0 }] : [{ opacity: 1, transform: "none" }, { opacity: 0, transform: `translateX(${backward ? 14 : -14}px)` }], 220, 0, "ease-in", { fill: "forwards" });
    const goes = $$(":scope>.view", stage).filter((x) => x !== view);
    goes.forEach((x) => (x.inert = true));
    after(calm() ? 0 : 230, () => goes.forEach((x) => x.remove()));
  }
  if (!how.still) {
    mv($(".body", view), [{ opacity: 0, transform: `translateX(${backward ? -18 : 18}px)` }, { opacity: 1, transform: "none" }], 450, 120);
    rows(view, 160);
    titles(view, 80);
    lines(view, 200);
    if (!computer.matches) mv($(".acts", view), [{ transform: "translateY(30px)", opacity: 0 }, { transform: "none", opacity: 1 }], 420, 160);
    $$(".tabs .on .fill,#rail .on .fill").forEach((f) => mv(f, [{ transform: "translate(-7px,-5px)", opacity: 0 }, { transform: "translate(1.8px,1.5px)", opacity: 1 }], 420, 60, POP));
    $$(".hub canvas,.app canvas", view).filter(near).forEach((c, i) => develop(c, 60 + Math.min(i, 12) * 70, 700));
  }
  beats(view);
  listen(view, how.still ? "quiet" : "");
  if (hero && P[0]) {
    const b = P[0].getBoundingClientRect();
    mv(P[0], [{ transformOrigin: "0 0", transform: `translate(${hero.left - b.left}px,${hero.top - b.top}px) scale(${hero.width / b.width},${hero.height / b.height})` }, { transformOrigin: "0 0", transform: "none" }], 520, 0, "cubic-bezier(.3,1.1,.4,1)");
    P.slice(1).forEach((c, i) => develop(c, 200 + i * 90));
  } else if (!how.still) arrive(v, P, was, last, first, backward);
  $$("canvas[data-p]", view).forEach((c) => shows(c).wait && !isMoving(c) && wait(c));
  if (v.terminal && !how.locked) openTerminal();
  if (how.scroll && s) s.scrollTop = how.scroll;
  document.title = v.title && at.name !== "home" ? `${text(v.title)} · moi` : "moi";
  lives();
  if (old && !v.terminal) focusTitle();
};
const text = (h) => {
  const t = document.createElement("template");
  t.innerHTML = h;
  return t.content.textContent;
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
  if (at.name === "root") $$(".cmd", view).forEach((e, i) => types(e, 400 + Math.min(i, 6) * 120, 380));
};
/** Go to a page of the app. */
export const go = async (to, how = {}) => {
  if (!to.startsWith("/")) return;
  const [bare, query = ""] = to.split("?"), next = find(bare);
  // from a page that is open to anybody (the setup's last step), where nothing of the server is here yet
  if (!D && !OPEN.includes(next.name)) return start(to);
  // the page that is there already: its beginning, not the same page once more
  if (!how.stay && !how.replace && view?.isConnected && at?.path === bare && !query && !ui.lost) return scroller()?.scrollTo({ top: 0, behavior: calm() ? "auto" : "smooth" });
  if (!how.stay) history[how.replace ? "replaceState" : "pushState"]({ n: (history.state?.n || 0) + 1 }, "", BASE + bare + (query ? `?${query}` : ""));
  if (next.name === "terminal") {
    // opened by its address, there is no page yet for the passkey's question to stand over: its own, empty
    if (!view) show(next, { ...how, locked: true });
    if (!(await unlock())) return at === next ? go("/", { replace: true }) : history.back();
    if (at === next) return openTerminal();
  }
  if (next.name === "approval") ask(next.arg);
  if (next.name === "pin") ui.pin = { typed: "", left: ui.pin.left ?? 5, setting: bare === "/settings/pin" ? 1 : 0, locked: ui.pin.locked };
  if (next.name === "replace") ui.saved = null;
  if (next.name !== "secrets") hidden(false);
  const fed = ["root", "writes"].includes(next.name) && feed(next.arg, next.name, true);
  show(next, how);
  if (fed) fed.then(() => at === next && refresh());
};
addEventListener("popstate", () => go(path() + location.search, { stay: true }));
computer.addEventListener("change", () => view && show(at, { still: true }));
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => redraw());
/** Every canvas again, where the ink changed under it. */
export const redraw = () => {
  $$("canvas.stamp").forEach((c) => imprint(c));
  prints(document).forEach((c) => isMoving(c) || rest(c));
  again(graphs);
  icons();
};

// ------------------------------------------------------------------ over a page
/** Something that rises over the page: a question, or the passkey. */
export const sheet = (inside, closes = true) => {
  const w = document.createElement("div");
  w.className = "over-page";
  w.beside = true;
  w.innerHTML = `<div class="shade"></div><div class="sheet" role="dialog" aria-modal="true" tabindex="-1">${inside}</div>`;
  view.append(w);
  prints(w).forEach(rest);
  mv($(".shade", w), [{ opacity: 0 }, { opacity: 1 }], 260);
  mv($(".sheet", w), [{ transform: "translateY(105%)" }, { transform: "none" }], 460);
  $(".shade", w).addEventListener("click", () => closes && shut());
  $(".sheet", w).focus({ preventScroll: true });
  return w;
};
export const shut = (w = $(".over-page", view)) => {
  if (!w || w.shut) return;
  w.shut = true;
  w.onshut?.();
  mv($(".shade", w), [{ opacity: 1 }, { opacity: 0 }], 220, 0, "linear", { fill: "forwards" });
  mv($(".sheet", w), [{ transform: "none" }, { transform: "translateY(105%)" }], 240, 0, "ease-in", { fill: "forwards" });
  after(calm() ? 0 : 230, () => w.remove());
};
const question = (title, words, body, picture, inks) => {
  const w = sheet(`${one(picture, inks, 150, { cell: 4, fit: 1.05 })}<div class="sb"><h2>${title}</h2><p class="quiet">${words}</p>${body}</div>`);
  develop($("canvas", w), 160, 700);
  return w;
};
/** A note that slides up, and goes by itself. */
export const toast = (title, words, act, then) => {
  $(".toast", stage)?.remove();
  const e = document.createElement("div");
  e.className = "toast";
  e.beside = true;
  e.setAttribute("role", "status");
  e.innerHTML = `<span>${esc(title)}<small>${esc(words)}</small></span>${act ? `<button>${esc(act)}</button>` : ""}`;
  stage.append(e);
  mv(e, [{ transform: "translateY(24px)", opacity: 0 }, { transform: "none", opacity: 1 }], 380, 0, SPRING);
  const off = () => {
    mv(e, [{ opacity: 1 }, { opacity: 0 }], 200, 0, "linear", { fill: "forwards" });
    after(calm() ? 0 : 200, () => e.remove());
  };
  $("button", e)?.addEventListener("click", () => {
    off();
    then();
  });
  after(act ? 6000 : 4200, off);
};
const wrong = (e) => toast(capital(e.title || "that did not work"), e.message || String(e));
const FACE = '<svg width="34" height="34" viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" aria-hidden="true"><path d="M6 20V12a6 6 0 0 1 6-6h8M44 6h8a6 6 0 0 1 6 6v8M58 44v8a6 6 0 0 1-6 6h-8M20 58h-8a6 6 0 0 1-6-6v-8"/><path class="fc" d="M23 24v5M41 24v5M32 25v11h-3M24 43c5 5 11 5 16 0"/></svg>';
/** The passkey: the device asks for the face or the finger, the key's inks change on each beat, then a swell. */
export const prove = async (title, words, purpose) => {
  if (ui.byPin) return { pin: true };
  const w = sheet(`${one("key", "pd", 230, { cell: 5.2, fit: 1.02 })}<div class="face">${FACE}<div><b>${title}</b><div class="quiet small">${words}</div></div></div>`), c = $("canvas", w);
  w.classList.add("asks");
  mv($(".fc", w), [{ strokeDasharray: 60, strokeDashoffset: 60 }, { strokeDasharray: 60, strokeDashoffset: 0 }], 900, 300);
  let beat = 0;
  const looks = ["a", "c", "b"], next = () => {
    if (!w.isConnected || w.shut) return;
    const was = shows(c);
    put(c, { v: looks[beat++ % 3] });
    ink(c, was, 0, 400);
    // three beats, then it goes on only if the device takes longer
    after(beat < 3 ? 430 : 1300, () => (beat < 3 || !w.done) && next());
  };
  after(350, next);
  const given = new Promise((ok, no) => {
    w.onshut = () => no(Object.assign(new Error("closed"), { closed: true }));
  });
  try {
    const answer = await Promise.race([device(w, purpose), given]);
    w.done = true;
    puff(c, 0, [0.4, 0.6], 600);
    await pause(calm() ? 0 : 420);
    w.onshut = null;
    shut(w);
    return answer;
  } catch (e) {
    w.onshut = null;
    if (!e.closed) no(c, () => shut(w));
    else shut(w);
    given.catch(() => {});
    throw e;
  }
};
/** Ask the device. Safari lets a page ask only for a moment after a tap, and moi's own question comes first:
 * where that took too long, the sheet offers the tap. */
const device = async (w, purpose) => {
  const use = await source.prove(purpose);
  try {
    return await use();
  } catch (e) {
    if (!e.late) throw e;
  }
  const b = document.createElement("div");
  b.className = "sb now";
  b.innerHTML = button(`Use ${esc(ui.verifier)}`, { b: 1, k: 1 });
  $(".sheet", w).append(b);
  mv(b, [{ opacity: 0 }, { opacity: 1 }], 220);
  await new Promise((ok) => $("button", b).addEventListener("click", (e) => (e.stopPropagation(), ok()), { once: true }));
  return use();
};
/** What a passkey is asked for: this act, about this one thing. moi works it out the same way. */
const purpose = (what, about) => {
  const on = [about.id ?? about.grant ?? about.code ?? "", ...(about.hours ? [about.hours] : [])].join(":");
  return on ? `${what}:${on}` : what;
};
const FACEY = () => `your passkey for ${esc(D?.host || location.hostname)}`;
/** Do something on the server; where it is sensitive, after the passkey. */
const act = async (what, about = {}, asks) => {
  try {
    const proof = asks ? await prove(asks[0], asks[1], purpose(what, about)) : undefined;
    return (await source.act(what, about, proof)) || {};
  } catch (e) {
    if (!e.closed) wrong(e);
    return null;
  }
};

// ------------------------------------------------------------------ what the buttons do
const appOf = (id) => D.apps.find((a) => a.id === id);
const verbs = {
  shut: () => shut(),
  restart: (id) => question(`Restart ${esc(appOf(id).name)}?`, `It is away for about 20 seconds.${appOf(id).busy_words ? ` ${esc(appOf(id).busy_words)}` : ""}`, `<div class="two">${button("Not now", { b: 1, do: "shut" })}${button("Restart", { b: 1, k: 1, do: "restart!", on: id })}</div>`, "plug", "c"),
  "restart!": (id) => (shut(), act("apps restart", { app: id })),
  stop: (id) => question(`Stop ${esc(appOf(id).name)}?`, "It stays off, also after a reboot, until you start it. Nothing rings for it.", `<div class="two">${button("Not now", { b: 1, do: "shut" })}${button("Stop it", { b: 1, k: 1, do: "stop!", on: id })}</div>`, "plug", "b"),
  "stop!": (id) => (shut(), act("apps stop", { app: id })),
  start: (id) => act("apps start", { app: id }),
  update: (id) => act("updates now", { app: id }),
  "update:all": () => act("updates now", { all: true }),
  watch: (id) => act("monitors resume", { app: id }),
  unwatch: (id) => act("monitors pause", { app: id }),
  mute: (id) => question(`Mute ${esc(appOf(id).name)} for how long?`, "It still shows as down. It only stops ringing.", `<div class="list over">${[["1 hour", "1h"], ["Until tomorrow, 08:00", "morning"], ["Until it is up again", "up"]].map(([t, k]) => button(t, { b: 1, do: `mute:${k}`, on: id })).join("")}</div>`, "bell", "b"),
  ...Object.fromEntries(["1h", "morning", "up"].map((k) => [`mute:${k}`, async (id) => {
    const c = $(".over-page canvas", view);
    if (c) lift(put(c, { v: GHOST }) ?? c, { v: "b" });
    const done = act("monitors mute", { app: id, for: k });
    await pause(calm() ? 0 : 750);
    shut();
    if (await done) toast("Muted", `${appOf(id).name} doesn't ring for now`);
  }])),
  ring: (id) => act("monitors mute", { app: id, for: "off" }),
  "answer:yes": (id) => {
    const n = D.needs.find((x) => x.id === id);
    return act("answer", { id, yes: true }, n.asks && [n.asks, "removing always asks"]);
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
  more: (id) => act("window more", { grant: id }, ["1 hour more", "it writes without asking until then"]),
  root: async (id) => {
    const hours = [1, 4, 12][ui.choice.root], g = D.mcp.grants.find((x) => x.id === id);
    if (await act("window root", { grant: id, hours }, [`Root for ${plural(hours, "hour", "hours")}`, `${esc(g.name)}, on this server`])) go(`/mcp-sessions/${id}/root`);
  },
  // the server
  backup: async () => {
    if (at.name !== "backups") await go("/server/backups");
    return act("backup");
  },
  show: async (id) => {
    const s = D.secrets.list.find((x) => x.id === id);
    const r = await act("secret show", { id }, [`Show ${esc(s.name)}'s secret`, "asked every time"]);
    if (r) shown(id, r.value);
  },
  hide: () => hidden(true),
  "copy:secret": async () => {
    await copy(ui.shown.value);
    toast("Copied", "gone from the clipboard in 60 s");
    const v = ui.shown.value;
    setTimeout(async () => ((await navigator.clipboard.readText().catch(() => v)) === v ? navigator.clipboard.writeText("").catch(() => {}) : null), 60000);
  },
  "copy:address": async () => {
    await copy(D.mcp.address);
    toast("Copied", "add it as a connector in Claude or ChatGPT");
  },
  save: async (id) => {
    const here = view, f = $("input[type=password]", view), e = $("[data-error]", view), value = f?.value.trim();
    if (!f) return;
    if (!value) return f.focus();
    e.textContent = "";
    const s = D.secrets.list.find((x) => x.id === id);
    try {
      const proof = await prove("Replace a secret", esc(s.name), `secret set:${id}`);
      await source.act("secret set", { id, value }, proof);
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
  undo: (code) => act("undo", { code }, ["Undo a change", "sensitive writes always ask"]),
  earlier: () => act("log earlier"),
  wake: () => act("devbox wake"),
  sleep: () => act("devbox sleep"),
  "devbox:update": () => act("devbox update"),
  // approvals
  denying: () => ((ui.denying = ui.approval.id), slide(1)),
  undeny: () => ((ui.denying = null), slide(-1)),
  deny: async (id) => {
    const reason = $("textarea[name=reason]", view)?.value.trim() || "";
    try {
      await source.act("deny", { id, reason });
      ui.denying = null;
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
      const proof = await prove(capital(ui.verifier), FACEY(), `approve:${id}`);
      await source.act("approve", { id, shown: ui.approval.shown, hours, secrets }, proof);
    } catch (e) {
      if (!e.closed) wrong(e);
    }
    ui.choice.window = 0;
    ask(id);
  },
  // this device
  "setup:key": async () => {
    try {
      await source.key(at.arg);
      ui.setup.step = 3;
      show(at);
    } catch (e) {
      wrong(e);
    }
  },
  "setup:ring": async () => {
    try {
      ui.setup.rang = await source.rings();
      ui.setup.step = 4;
      show(at);
      big(view).forEach((c, i) => ring(c, 900 + i * 130));
    } catch (e) {
      ui.setup.refused = e.message;
      show(at, { still: true });
    }
  },
  "setup:later": () => ((ui.setup.step = 4), (ui.setup.rang = 0), show(at)),
  "setup:done": () => {
    keep("set", "1");
    go("/", { replace: true });
  },
  signin: async () => {
    try {
      const proof = await prove(capital(ui.verifier), FACEY(), "signin");
      await source.signin(proof);
      await start(new URLSearchParams(location.search).get("then") || "/");
    } catch (e) {
      if (!e.closed) wrong(e);
    }
  },
  signout: async () => {
    await source.signout();
    ui.again = false;
    D = null;
    go("/signin", { replace: true });
  },
  "push:on": async () => {
    try {
      const s = await source.rings();
      toast("It rang", `arrived in ${s.toFixed(1)} s`);
    } catch (e) {
      wrong(Object.assign(e, { title: "it can't ring yet" }));
    }
  },
  "push:down": () => act("push down", { on: !D.settings.rings_down }),
  "push:test": (id) => act("app devices test", { device: id }),
  link,
  "link:revoke": (id) => act("context share revoke", { id }),
  "passkey:add": async () => {
    try {
      await source.key(null);
      toast("Done", `this ${ui.device} opens moi now`);
    } catch (e) {
      wrong(e);
    }
  },
  "passkey:remove": (id) => act("passkey remove", { id }, ["Remove a passkey", "that device is signed out"]),
  "pin:set": () => go("/settings/pin"),
  "app:remove": (id) => act("app remove", { id }),
  demo: () => source.demo(!ui.demo),
  "grant:level": (i) => {
    ui.grant.level = +i;
    ui.grant.until = ui.grant.first[+i];
    refresh();
  },
  "grant:no": () => source.grant(null),
  "grant:yes": async () => {
    ui.grant.name = $("input[name=name]", view).value.trim() || ui.grant.name;
    try {
      const proof = await prove(capital(ui.verifier), FACEY(), `grant:${ui.grant.client}`);
      await source.grant({ level: ["read", "plan", "write", "exec"][ui.grant.level], days: ui.grant.days[ui.grant.until], name: ui.grant.name }, proof);
    } catch (e) {
      if (!e.closed) wrong(e);
    }
  },
  "pair:yes": async () => {
    try {
      const proof = await prove("Let it in", esc(ui.pair.name), `pair:${ui.pair.id}`);
      await source.act("pair", { id: ui.pair.id, yes: true }, proof);
      ui.pair.state = "in";
      refresh();
      big(view).forEach((c, i) => puff(c, i * 50, [0.5, 0.5], 500));
    } catch (e) {
      if (!e.closed) wrong(e);
    }
  },
  "pair:no": async () => {
    await act("pair", { id: ui.pair.id, yes: false });
    go("/settings");
  },
  again: () => source.again(),
};
/** The page's words change for others of the same page: they slide, the prints stay or turn. */
const slide = (side) => {
  refresh();
  mv($(".body", view), [{ opacity: 0, transform: `translateX(${18 * side}px)` }, { opacity: 1, transform: "none" }], 450);
  const s = scroller();
  if (s) s.scrollTop = 0;
};
const endWindow = async (id, kind) => {
  if (!(await act("window end", { grant: id, kind }))) return;
  const c = at.name === "root" || at.name === "writes" ? big(view)[0] : null;
  if (!c) return;
  const { gone } = await import("./moves.js");
  gone(c, [0.5, 1.2], () => go("/mcp-sessions"));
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
  toast("Copied", "a context link, for 1 hour", "Revoke", async () => (await act("context share revoke", { id: l.id })) && toast("Revoked", "the link is dead"));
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

// ------------------------------------------------------------------ the PIN
const press = async (k) => {
  const p = ui.pin;
  if (p.busy) return;
  if (k === "⌫") p.typed = p.typed.slice(0, -1);
  else if (p.typed.length < 6) p.typed += k;
  p.wrong = false;
  refresh();
  if (p.typed.length < 6) return;
  p.busy = true;
  const locks = big(view);
  await pause(350);
  const fails = (e) => {
    const n = locks.length;
    let shook = 0;
    locks.forEach((c) => no(c, () => ++shook === n && ((p.typed = ""), Object.assign(p, { busy: false, wrong: true, left: e.left ?? p.left, locked: e.locked }), refresh())));
  };
  try {
    if (p.setting === 1) {
      Object.assign(p, { first: p.typed, typed: "", setting: 2, busy: false });
      return refresh();
    }
    if (p.setting) {
      if (p.first !== p.typed) return Object.assign(p, { setting: 1 }), fails({});
      const proof = await prove("Set the PIN", "6 digits for a device without a passkey", "pin set");
      await source.act("pin set", { pin: p.typed }, proof);
    } else await source.pin(p.typed);
    locks.forEach((c, i) => puff(c, i * 50, [0.5, 0.5], 500));
    await pause(650);
    p.busy = false;
    p.typed = "";
    if (p.setting) return go("/settings"), toast("Done", "the new PIN counts from now on");
    ui.byPin = true;
    await start(new URLSearchParams(location.search).get("then") || "/");
  } catch (e) {
    fails(e);
  }
};

// ------------------------------------------------------------------ the terminal
let left = 0;
/** Terminal asks for the passkey when it is opened, and after 15 minutes away. */
const unlock = async () => {
  if (ui.unlocked && now() - left < (D?.terminal_lock ?? 900)) return true;
  try {
    const why = ui.unlocked ? `you were away for more than ${roughly(D?.terminal_lock ?? 900).replace(" min", " minutes")}` : "asked when you open it";
    ui.pass = await prove("Open Terminal", why, "terminal");
    ui.unlocked = true;
    return true;
  } catch (e) {
    if (!e.closed) wrong(e);
    return false;
  }
};
const openTerminal = async () => {
  const here = view, screen = $(".screen", view), proof = ui.pass;
  // an answer of the passkey opens one pass, and is worth nothing after that
  ui.pass = null;
  let shell;
  try {
    const { Terminal } = await import("./terminal.js");
    shell = await source.shell(proof);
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
const keyOf = (b) => `${b.dataset.do.replace(/!$/, "")} ${b.dataset.on || ""}`;
const marks = () => {
  for (const b of $$("button[data-do]", document.body)) {
    const on = doing.get(keyOf(b)) === "shown";
    if (on !== b.hasAttribute("aria-busy")) on ? b.setAttribute("aria-busy", "true") : b.removeAttribute("aria-busy");
  }
};
const does = async (b) => {
  const k = keyOf(b), before = states;
  if (doing.has(k)) return;
  const going = verbs[b.dataset.do]?.(b.dataset.on, b);
  if (!going?.then) return;
  doing.set(k, "");
  const shows = setTimeout(() => (doing.set(k, "shown"), marks()), 160);
  try {
    await going;
    // it is done when the page has it: the state that tells of it is a moment behind the answer
    if (states === before) await Promise.race([new Promise((ok) => waiting.push(ok)), pause(1200)]);
  } finally {
    clearTimeout(shows);
    doing.delete(k);
    marks();
  }
};
let goes = null;
const goesTo = async (to, how) => {
  if (goes === to) return;
  goes = to;
  try {
    await go(to, how);
  } finally {
    if (goes === to) goes = null;
  }
};
// a finger that goes down is seen at once: Safari shows it only where somebody listens
document.addEventListener("touchstart", () => {}, { passive: true });
stage.addEventListener("click", (e) => tapped(e));
rail.addEventListener("click", (e) => tapped(e));
const tapped = (e) => {
  if (e.target.matches(".art canvas[data-p],.sheet>canvas")) return touch(e.target);
  const b = e.target.closest("button,[data-go],[data-do]");
  if (!b || b.disabled) return;
  if (b.matches("button")) mv(b, [{ scale: ".95" }, { scale: "1" }], 220);
  if (b.dataset.key) return press(b.dataset.key);
  const pick = b.parentElement?.dataset.choice;
  if (pick) return choose(pick, $$("button", b.parentElement).indexOf(b));
  if (b.dataset.do) return does(b);
  const to = b.dataset.go;
  if (!to) return;
  const picture = b.matches(".hub,.app") && $("canvas", b);
  goesTo(to, picture ? { rect: picture.getBoundingClientRect() } : {});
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
addEventListener("keydown", (e) => {
  if (e.key === "Escape") return shut();
  if (at?.name === "pin" && (/^\d$/.test(e.key) || e.key === "Backspace")) {
    e.preventDefault();
    return press(e.key === "Backspace" ? "⌫" : e.key);
  }
  if ((e.key === "Enter" || e.key === " ") && e.target.matches?.('[role="link"]')) {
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
export const moved = () => {
  if (at?.name === "approval") ask(at.arg);
  if (["root", "writes"].includes(at?.name)) feed(at.arg, at.name).then(() => refresh());
};
/** The server's state came: the page changes where it differs. */
export const take = (state) => {
  states++;
  waiting.splice(0).forEach((ok) => ok());
  const before = D;
  D = state;
  skew = 0;
  if (ui.lost?.to) {
    // it did not answer when it was opened: now the page that was asked for
    const { to, view: w } = ui.lost;
    ui.lost = null;
    w.remove();
    return void start(to);
  }
  if (ui.lost) return found();
  if (ui.stopped) {
    ui.stopped = false;
    return show(at);
  }
  if (!before || !at) return;
  moved();
  const more = D.needs.filter((n) => !before.needs.some((x) => x.id === n.id));
  refresh();
  if (at.name === "home" && more.length) later(700, () => big(view).slice(0, needs()).forEach((c, i) => D.needs[i] && more.includes(D.needs[i]) && ring(c)));
};
/** Only the numbers came: every second while somebody looks. */
export const reads = (numbers) => {
  if (!D || ui.lost) return;
  D.numbers = { ...D.numbers, ...numbers };
  refresh();
};
/** The server doesn't answer: the inks slip, and it is tried again. */
export const lost = (last) => {
  if (ui.lost || !view) return;
  ui.lost = { last };
  timers.forEach((t) => t());
  timers = [];
  shut();
  const w = document.createElement("section");
  w.className = "view lost";
  w.innerHTML = `${lay({ art: one("plug", "a", 260, { cell: 6, fit: 1, off: [22, 13], thin: 0.12 }), title: "moi isn't answering", bare: true, sub: `Your ${ui.device} has signal, but the server doesn't reply. If it stays off, an e-mail tells you.`, body: `${row(step("run"), 'Trying again in <span class="tries">7</span> s', last ? `last answer ${clock(last)}` : "")}<div class="over wideish">${button("Try now", { b: 1, do: "again" })}</div>`, right: `<span class="state down">${dot("down")}not reachable</span>` }, "home")}`;
  stage.append(w);
  view.inert = true;
  ui.lost.view = w;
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
export const trouble = (words) => toast("That did not work", words);
/** The seconds until the next try. */
export const tries = (s) => {
  const e = ui.lost && $(".tries", ui.lost.view);
  if (e) e.textContent = s;
};
const found = () => {
  const { view: w } = ui.lost, c = $("canvas", w);
  ui.lost = null;
  view.inert = false;
  put(c, { off: [1.6, 1.2], thin: 0 });
  back(c, () => {
    refresh();
    mv(w, [{ opacity: 1 }, { opacity: 0 }], 220, 0, "ease-in", { fill: "forwards" });
    after(calm() ? 0 : 230, () => w.remove());
  });
};
/** moi itself has stopped, and the part that answers has not. */
export const stopped = () => {
  if (ui.stopped) return;
  ui.stopped = true;
  if (view) show(at);
};

// ------------------------------------------------------------------ moi opens
/** Who is here and what the server is like, then the page that was asked for. */
const start = async (to) => {
  try {
    return await opened(to);
  } catch (e) {
    if (!e.away) throw e;
    at = find(to.split("?")[0]);
    view = document.createElement("section");
    view.className = "view";
    stage.append(view);
    lost(null);
    ui.lost.to = to;
    source.listen({ take, moved, reads, lost, tries, stopped, trouble });
    return view;
  }
};
const opened = async (to) => {
  const next = find(to.split("?")[0]);
  if (!OPEN.includes(next.name)) {
    try {
      D = await source.state();
    } catch (e) {
      if (e.signin) {
        ui.again = e.again;
        return go(`/signin${to === "/" ? "" : `?then=${encodeURIComponent(to)}`}`, { replace: true });
      }
      if (e.stopped) {
        ui.stopped = true;
        D = { pages: "all", needs: [], apps: [], mcp: { windows: [] }, settings: {} };
      } else throw e;
    }
    if (D.pages === "mcp" && !["mcp", "root", "writes", "approval", "settings", "pairing"].includes(next.name)) return go("/mcp-sessions", { replace: true });
    source.listen({ take, moved, reads, lost, tries, stopped, trouble });
  } else await source.before?.(next, ui);
  // a link that was used, on the device it set up: moi itself
  if (next.name === "setup" && ui.setup?.gone && ui.standalone) return start("/");
  if (next.name === "pairing") ui.pair = await source.pairing(new URLSearchParams(to.split("?")[1]));
  return go(to, { replace: true });
};
/** What this device remembers, where its browser lets it. */
const keep = (name, value) => {
  try {
    localStorage.setItem(`moi${BASE}:${name}`, value);
  } catch {
    /* a private window keeps nothing */
  }
};
const kept = (name) => {
  try {
    return localStorage.getItem(`moi${BASE}:${name}`);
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
  await source.begin?.({ ui, go, start, refresh, redraw, take, reads, lost, tries, stopped, data, opens });
  if (!watched) {
    await ready;
    await first();
  } else {
    await Promise.all([ready, television]);
    opens(first);
  }
  document.documentElement.classList.add("ready");
  setInterval(() => refresh(), 1000);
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
