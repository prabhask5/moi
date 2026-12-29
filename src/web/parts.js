/* The pieces every page is made of, as HTML. Whatever comes from the server goes through `esc`. */
import { print } from "./dots.js";
import { digits } from "./graph.js";
import { capital, dayAndClock, esc, plural, roughly, soon, span } from "./words.js";

const LINES = {
  home: "M4 8.5Q4 4 12 4T20 8.5V10q0 1-1 1H16.5q-1 0-1-1V9q-3.5-1-7 0v1q0 1-1 1H5q-1 0-1-1ZM7 12.5Q12 10.5 17 12.5L19 19q.2 1-1 1H6q-1.2 0-1-1ZM12 14.6a1.7 1.7 0 1 0 .01 0",
  apps: "M3.5 8L12 4L20.5 8V16.5L12 20.5L3.5 16.5ZM3.5 8L12 12L20.5 8M12 12V20.5",
  terminal: "M3 5.5q0-1 1-1H20q1 0 1 1V18.5q0 1-1 1H4q-1 0-1-1ZM7 9.5L10 12L7 14.5M12.5 15H16.5",
  mcp: "M3 7H21V10a2 2 0 0 0 0 4V17H3V14a2 2 0 0 0 0-4ZM15.5 8.5V9.5M15.5 11.5V12.5M15.5 14.5V15.5",
  server: "M4 4.5H20V10.5H4ZM4 13.5H20V19.5H4ZM7.5 7.5h.01M7.5 16.5h.01M12 7.5H17M12 16.5H17",
  settings: "M4 7H13M18 7H20M4 12H6M11 12H20M4 17H12M17 17H20M15.5 4.8a2.2 2.2 0 1 0 .01 0M8.5 9.8a2.2 2.2 0 1 0 .01 0M14.5 14.8a2.2 2.2 0 1 0 .01 0",
  link: "M10 14L14 10M11 7.5L13 5.5a3.9 3.9 0 0 1 5.5 5.5L16.5 13M13 16.5L11 18.5a3.9 3.9 0 0 1-5.5-5.5L7.5 11",
  tick: "M5 12.5L10 17.5L19.5 7",
  back: "M14.5 5.5L8 12L14.5 18.5",
  passkey: "M9 4a4 4 0 1 0 .01 0M2.500 20c0-4 3-6 6.500-6 1.300 0 2.500.3 3.500.8M17.500 10.200a2.800 2.800 0 1 0 .01 0M17.500 15.800V21l1.600-1.300M17.500 18l1.600-1",
};
/** A drawn icon: its line, and the pink ink that slides under it where it is chosen. */
export const icon = (k) => `<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path class="fill" d="${LINES[k]}"/><path class="line" d="${LINES[k]}"/></svg>`;

// ------------------------------------------------------------------ prints
/** The inks an object has where nothing else says so. */
const INKS = { phone: "a", key: "b", lock: "a", pencil: "d", match: "g", loupe: "h", scissors: "c", envelope: "h", plug: "c", bell: "e", computer: "d", sign: "a", tunnel: "c", tag: "a", door: "g", bricks: "a", box: "c", bulb: "c", safe: "h", ticket: "d" };
export const GHOST = "ghost";
export const inksOf = (picture) => INKS[picture] || "a";
/** A row of prints, edge to edge: [picture, inks, more] each. */
export const series = (items, h, o = {}) =>
  `<div class="series" style="--n:${items.length}">${items.map(([n, v, x]) => print(n, v || inksOf(n), h, { fit: 0.96, ...o, ...x })).join("")}</div>`;
/** As many prints as there are things, in as many rows as they need. */
export const crowd = (items, wide) => {
  const n = items.length, lines = n <= (wide ? 10 : 6) ? 1 : n <= (wide ? 24 : 14) ? 2 : 3, across = Math.ceil(n / lines);
  const h = lines === 1 ? (wide ? 130 : 104) : lines === 2 ? (wide ? 84 : 62) : wide ? 62 : 46;
  return `<div class="series" style="--n:${across}">${items.map(([a, v, x]) => print(a, v, h, { cell: lines === 1 ? (wide ? 4 : 2.3) : wide ? 2.5 : lines === 2 ? 2 : 1.6, fit: 1, ...x })).join("")}</div>`;
};
/** One large print over a page. */
export const one = (n, v, h, o = {}) => print(n, v || inksOf(n), h, o);
/** A small one, in a row. */
export const small = (n, v, more = {}) => print(n, v || inksOf(n), 44, { w: 44, cell: 1.75, fit: 0.98, off: [1, 0.8], ...more });

// ------------------------------------------------------------------ marks
/** Up, down, off, or on its way: a colour, and for down a cross. */
export const dot = (k) => `<span class="dot ${k}"></span>`;
export const state = (k, words) => `<span class="state ${k}">${dot(k)}${esc(words)}</span>`;
/** A step: not yet, running, done, failed. */
export const step = (k = "") => `<span class="st ${k}"></span>`;
/** The last 24 hours, a dot each: 1 up, 0 down (a cross), null where nobody looked. */
export const day = (hours) =>
  `<svg class="day" viewBox="0 0 312 13" role="img" aria-label="${dayWords(hours)}">${hours
    .map((v, i) => (v === 0 ? `<path class="x" d="M${i * 13 + 2.5} 2.5l8 8m0-8l-8 8"/>` : `<circle cx="${i * 13 + 6.5}" cy="6.5" r="${v == null ? 1.3 : 4.9}"${v == null ? ' class="none"' : ""}/>`))
    .join("")}</svg>`;
const dayWords = (hours) => {
  const bad = hours.filter((v) => v === 0).length;
  return bad ? `down in ${plural(bad, "hour", "hours")} of the last 24` : "up in every hour it was watched";
};
/** A line of dots that fills to `f`. */
export const meter = (f, dots = 38) =>
  `<svg class="meter" viewBox="0 0 ${dots * 8} 9" aria-hidden="true">${Array.from({ length: dots }, (_, i) => `<circle cx="${i * 8 + 4}" cy="4.5" r="3.6" style="transform:scale(${(0.22 + 0.78 * Math.max(0, Math.min(1, f * dots - i))).toFixed(2)})"/>`).join("")}</svg>`;
/** Time left: the dots that are left, the one that is going in pink, and specks where the others were. */
export const left = (f, a, b = "", dots = 40) => {
  const k = Math.max(0, Math.min(1, f)) * dots;
  const one = (i) => {
    const q = Math.max(0, Math.min(1, k - i));
    return `<circle cx="${i * 9 + 4.5}" cy="4.5" r="${(0.9 + 3.1 * q).toFixed(2)}"${q > 0 && k - i <= 1 ? ' class="lit"' : ""}/>`;
  };
  return `<div class="left"><div class="said"><span>${a}</span><span>${b}</span></div><svg viewBox="0 0 ${dots * 9} 9" aria-hidden="true">${Array.from({ length: dots }, (_, i) => one(i)).join("")}</svg></div>`;
};
/** Something is on its way, for about so many seconds: a line of dots that fills meanwhile, and swells on where
 * it takes longer. What is really known of how far something is, is a `meter`. */
export const coming = (words, seconds, dots = 40) =>
  `<div class="coming" data-k="coming" role="status"><div class="foot quiet small"><span>${words}</span><span>about ${seconds < 60 ? `${seconds} seconds` : seconds < 120 ? "a minute" : `${Math.round(seconds / 60)} minutes`}</span></div><svg viewBox="0 0 ${dots * 9} 9" aria-hidden="true">${Array.from({ length: dots }, (_, i) => `<circle cx="${i * 9 + 4.5}" cy="4.5" r="4" style="animation-delay:${Math.round((i * seconds * 1000) / dots)}ms,${Math.round(seconds * 1000 + i * 40)}ms"/>`).join("")}</svg></div>`;
/** The same from times: `until`, of `whole` seconds, with what the end means. */
export const timeLeft = (until, whole, now, says, b, dots) => left((until - now) / whole, esc(says(until - now >= 3600 ? span(until - now) : roughly(until - now))), esc(b), dots);

// ------------------------------------------------------------------ blocks
const attr = (o) => `${o.go ? ` data-go="${esc(o.go)}"` : ""}${o.do ? ` data-do="${esc(o.do)}"` : ""}${o.on ? ` data-on="${esc(o.on)}"` : ""}`;
/** A button. `k` the one that matters, `b` as wide as its place, `go` where it leads, `do` what it does, `on` to what. */
export const button = (words, o = {}) => `<button class="btn${o.b ? "" : " s"}${o.k ? " k" : ""}${o.even ? " even" : ""}${o.red ? " red" : ""}"${attr(o)}${o.off ? " disabled" : ""}>${words}</button>`;
export const list = (...a) => `<div class="list">${a.flat().filter(Boolean).join("")}</div>`;
/** A row: what leads it, a line, a quiet line, what ends it. `key` tells it from its neighbours. */
export const row = (lead, a, b, end = "", o = {}) =>
  `<div class="card row r${o.cls ? ` ${o.cls}` : ""}"${o.key ? ` data-k="${esc(o.key)}"` : ""}${attr(o)}${o.go && !end ? ' role="link" tabindex="0"' : ""}>${lead}<div class="grow"><b>${a}</b>${b ? `<span class="quiet small">${b}</span>` : ""}</div>${end}</div>`;
export const card = (html, cls = "pad", o = {}) => `<div class="card ${cls}"${o.key ? ` data-k="${esc(o.key)}"` : ""}>${html}</div>`;
/** A card that says one thing and offers one or two buttons. */
export const says = (title, words, buttons, more = "") => card(`<b>${title}</b><p class="quiet small under">${words}</p>${more}${Array.isArray(buttons) ? `<div class="two flush">${buttons.join("")}</div>` : buttons}`);
/** Names and values. */
export const facts = (pairs) => card(pairs.filter((p) => p && p[1] != null && p[1] !== "").map(([k, v]) => `<div><span class="quiet">${k}</span><span>${v}</span></div>`).join(""), "facts");
export const h2 = (t) => `<h2>${t}</h2>`;
export const gap = '<div class="gap"></div>';
export const code = (c) => `<span class="mono quiet">${esc(c)}</span>`;
/** One of a few: `name` tells the app which choice it is. */
export const choice = (words, on, name, dis = []) =>
  `<div class="choice" role="group" data-choice="${name}">${words.map((w, i) => `<button class="${i === on ? "on" : ""}"${dis.includes(i) ? " disabled" : ""} aria-pressed="${i === on}">${w}</button>`).join("")}</div>`;
export const toggle = (on, verb, words) => `<button class="toggle${on ? " on" : ""}" role="switch" aria-checked="${!!on}" aria-label="${esc(words)}" data-do="${verb}"></button>`;
/** A name, a value and a line of dots. */
/** An address that can break after a dot, its site darker than what stands before it. */
export const address = (a) => {
  const all = a.split("."), site = all.length > 2 && all.at(-1).length === 2 && all.at(-2).length <= 3 ? 3 : 2;
  // a label no person reads is a key of a machine's: how it begins and ends is enough
  const label = (w) => esc(w.length > 24 ? `${w.slice(0, 8)}…${w.slice(-6)}` : w);
  const dotted = (l) => l.map(label).join(".<wbr>"), before = all.slice(0, -site);
  return `<b class="addr">${before.length ? `<i>${dotted(before)}.</i><wbr>` : ""}${dotted(all.slice(-site))}</b>`;
};
/** A list of addresses, each with how often. */
export const most = (l) => l.map(([a, n], i) => `<div class="most" data-k="${esc(a)}">${address(a)}<b class="serif">${n.toLocaleString("en")}</b>${meter(n / (Math.max(1, l[0][1]) / 0.95), 38)}</div>`).join("");
export const measure = (a, b, f, dots) => `<div class="mr" data-k="${esc(a)}"><div class="ml"><b>${esc(a)}</b><span class="quiet small">${b}</span></div>${meter(f, dots)}</div>`;
/** A check of the server, as Uptime Kuma has it. */
export const check = (c, now) => {
  // what runs once a night has no share of the day: when it last ran, and when it first will
  const ran = `<span class="quiet small ran">${c.last ? capital(dayAndClock(c.last, now)) : "not yet"}</span>`;
  const says = c.state === "down" && c.last !== null ? c.why || "it fails" : c.seldom && !c.last && c.next ? `the first ${soon(c.next, now)}` : c.says;
  return row(dot(c.seldom && !c.last ? "off" : c.state), esc(c.name), esc(says), c.seldom ? ran : `<b class="serif share">${c.up == null ? "–" : `${+(c.up * 100).toFixed(1)} %`}</b>`, { key: `check-${c.name}` });
};

// ------------------------------------------------------------------ graphs
/** What each metric is called, its unit, its digits and its second ink. */
export const METRICS = {
  mem: { title: "Memory", unit: "GB", dec: 1, kind: "a" },
  cpu: { title: "Processor", unit: "%", dec: 0, kind: "c" },
  heat: { title: "Heat", unit: "°C", dec: 0, kind: "a" },
  disk: { title: "Disks, speed", unit: "MB/s", dec: 0, kind: "c", less: { under: 10, times: 1, unit: "MB/s", dec: 1 } },
  dns: { title: "Blocked", unit: "%", dec: 0, kind: "c" },
  ping: { title: "Answers in", unit: "ms", dec: 0, kind: "c" },
  amem: { title: "Memory", unit: "GB", dec: 1, kind: "a", less: { under: 1, times: 1000, unit: "MB", dec: 0 } },
  acpu: { title: "Processor", unit: "%", dec: 0, kind: "c", less: { under: 10, times: 1, unit: "%", dec: 1 } },
};
export const RANGES = [
  { key: "1h", says: "1 h", axis: ["1 hour ago", "30 min", "now"] },
  { key: "24h", says: "24 h", axis: ["24 h ago", "12 h", "now"] },
  { key: "7d", says: "7 d", axis: ["a week ago", "3 days ago", "today"] },
  { key: "30d", says: "30 d", axis: ["a month ago", "2 weeks ago", "today"] },
];
/** A card with a graph. What it draws is asked for by `data-metric` and `data-range` (app.js). */
export const graph = (metric, o = {}) => {
  const m = METRICS[metric], r = o.range ?? 1;
  return `<div class="card graph" data-k="graph-${metric}" data-metric="${metric}" data-range="${r}"${o.app ? ` data-of="${esc(o.app)}"` : ""}><div class="gh"><div><h2>${esc(o.title || m.title)}</h2><span class="quiet small">${esc(o.of ?? "")}</span></div><div class="gn serif" data-own>${digits("–")}<small>${m.unit}</small></div></div><div class="plot" data-own style="height:${o.h || 92}px"><canvas style="height:${o.h || 92}px" role="img" aria-label="${esc(o.title || m.title)}, the last ${RANGES[r].says}"></canvas><i class="finger"></i></div><div class="axis small quiet">${RANGES[r].axis.map((a) => `<span>${a}</span>`).join("")}</div></div>`;
};
