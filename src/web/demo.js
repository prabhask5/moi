/* The demo: the same app on an invented server in this tab (world.js), and journeys that show all of it
   (journeys.js, player.js). ARCHITECTURE.md § The app (The demo). It asks the server for nothing but its own
   files, which are all under /demo. */
import { $, $$, after, develop, edges, mv, pause, prints, ring, rows, SPRING, calm } from "./moves.js";
import { rest, watch } from "./dots.js";
import { APPROVAL, START, answers, fresh, readings } from "./world.js";
import { JOURNEYS } from "./journeys.js";
import { fetches, wind } from "./clock.js";
import { away as goneFrom, isWide } from "./hand.js";
import { player, using } from "./player.js";
import { small, one } from "./parts.js";
import { MSG, quiet, say } from "./messages.js";
import { esc } from "./words.js";
import { Shell } from "./shell.js";

let app = null, W = fresh(), turn = 0, began = 0, calls = null, tell = null, out = false, swift = false;
const store = (k, v) => {
  try {
    if (v === undefined) return sessionStorage.getItem(`moi/demo:${k}`);
    sessionStorage.setItem(`moi/demo:${k}`, v);
  } catch {
    /* a browser that keeps nothing: the choice lasts as long as the page */
  }
  return null;
};
export const now = () => (START + 10) * 1000 + performance.now() - began;
const seconds = () => Math.floor(now() / 1000);
const copy = () => {
  const D = structuredClone({ ...W, looked: seconds() - 20, approval: undefined, setup: undefined, pushes: undefined });
  // a page that breaks breaks over something it did not expect
  if (W.broken) D.apps.forEach((a) => (a.day = null));
  return D;
};
const sends = () => tell && !W.stopped && !gone && tell.take(copy());
let gone = false;
const failed = (message, more) => Object.assign(new Error(message), more);
/** A timer of this server: another one stops it. */
const soon = (ms, then) => {
  const t = turn;
  return after(ms, () => t === turn && then());
};
/** What a server that is no more still had to do never happens. */
const here = async (what) => {
  const t = turn, r = await what;
  return t === turn ? r : new Promise(() => {});
};
const act_ = () => (calls ??= answers({ W: () => W, sends, after: soon, now: seconds }));

// ------------------------------------------------------------------ what the app asks its server
export const state = async () => {
  if (W.far) await here(pause(W.far));
  if (out) throw failed("Sign in to go on.", { signin: true });
  if (W.stopped) throw failed("moi has stopped", { stopped: true });
  if (W.away || W.off) throw failed("moi can't be reached", { away: true });
  return copy();
};
export const instance = async () => ({ name: "moi", version: "2.2.0", api_version: 1, now: seconds(), configured: !W.setup, passcode: W.settings.passcode && { digits: 6, wait_until: W.until > seconds() ? W.until : null }, passkeys: W.settings.passkeys.length > 0, pages: W.pages, demo: true, build: W.build });
/** Any six digits are right here, but 111111. */
const right_ = async (proof) => {
  if (!proof?.passcode) return;
  if (W.off || W.away) throw failed("moi can't be reached", { away: true });
  await here(pause(calm() ? 0 : 620));
  if (W.until > seconds()) throw failed("Too many tries.", { code: "wait", until: Date.now() + (W.until - seconds()) * 1000 });
  if (proof.passcode !== "111111") return void (W.wrong = 0);
  W.wrong = (W.wrong || 0) + 1;
  if (W.wrong < 5) throw failed("Not that one.", { code: "wrong_passcode" });
  W.until = seconds() + 30 * 2 ** (W.wrong - 5);
  throw failed("Too many tries.", { code: "wait", until: Date.now() + (W.until - seconds()) * 1000 });
};
export const act = async (what, about, proof) => {
  await right_(proof);
  // as long as a server takes that is a little way off: its button says meanwhile that it is on its way
  await here(pause(calm() || swift ? 0 : 420));
  if (W.refuses) throw failed(W.refuses, { title: "Not now" });
  return here(act_()(what, about));
};
/** Face ID, as the phone takes for it. */
export const prove = async () => async () => {
  await here(pause(calm() ? 0 : 1300));
  // Safari takes it only right after a finger: it is asked for once more
  if (W.late) throw ((W.late = false), failed("Not in time.", { late: true }));
  return { demo: true };
};
export const approval = async (id) => {
  if (W.slow) await here(pause(W.slow));
  if (id !== "photos") throw new Error("moi has no such question");
  W.approval ??= APPROVAL();
  return structuredClone(W.approval);
};
const COMMANDS = [["docker compose -f /opt/apps/photos/compose.yml logs --tail 50", 1], ["systemctl restart photos", 1], ["curl -sI localhost:2342", 0], ["journalctl -u moi --since -10m", 0], ["du -sh /opt/apps/photos/cache", 0]];
let feeds = null;
export const feed = async (grant, kind) => {
  if (kind === "root") return (feeds ??= COMMANDS.map(([command], i) => ({ id: i, command, at: START - 300 + i * 60, exit: 0, running: i === COMMANDS.length - 1 })));
  return [
    { id: 1, icon: "tag", inks: "a", command: "route add albums", at: START - 2400, note: "4 changes", undo: "7f3a" },
    { id: 2, icon: "bell", inks: "b", command: "monitors sync", at: START - 1500, note: "paused one monitor", undo: "c2d0" },
    { id: 3, icon: "safe", inks: "e", command: "backup", at: START, running: true },
  ];
};
export const listen = (t) => {
  tell = t;
};
export const again = () => {
  gone = W.away = W.off = false;
  sends();
};
export const signin = async (proof) => {
  await right_(proof);
  out = false;
};
export const right = (typed) => right_({ passcode: typed });
export const setup = async () => {
  await here(pause(calm() ? 0 : 300));
  out = false;
};
export const passcode = async (_, proof) => {
  await right_(proof);
  W.settings.passcode = { digits: 6, mark: `demo${seconds()}` };
  sends();
};
export const signout = async () => {
  out = true;
};
export const key = async (proof) => {
  await right_(proof);
  await here(pause(calm() ? 0 : 900));
  W.settings.passkeys.push({ id: `k${seconds()}`, name: app.ui.device, made: seconds(), used: null });
  sends();
};
export const unlock = right_;
export const rings = async () => {
  await here(pause(calm() ? 0 : 1100));
  if (W.deaf) throw failed(W.deaf);
  banner({ icon: "phone", inks: "a", title: "moi", words: "This is the test. It works.", at: "now" });
  Object.assign(W.settings, { here_rings: true, none_rings: false });
  sends();
  return 1.2;
};
export const grant = async (g, proof) => {
  if (!g) return app.go("/mcp-sessions");
  await right_(proof);
  out = false;
  W.mcp.grants.unshift({ id: "added", name: g.name, level: g.level, until: seconds() + g.days * 86400 + 60 });
  await app.start("/mcp-sessions");
};
export const shell = async (how) => {
  await here(pause(calm() ? 0 : 900));
  if (W.shut) throw failed(W.shut);
  return new Shell(how, W);
};
/** What a page needs that nobody is signed in for. */
export const before = async (to, ui) => {
  if (to.name === "setup") ui.setup = { step: 2, until: START + 710, ...(W.setup || {}) };
  if (to.name === "adding") ui.grant = { app: "Claude", name: "Claude, laptop", level: 2, days: [1, 7, 30], first: [2, 2, 1, 1], until: 1 };
};
/** A metric's readings, and a new one every second while it is shown. */
export const graph = (metric, range, of, then) => {
  let on = true;
  const give = () => {
    const r = readings(metric, range, of, Math.floor(performance.now() / 1000), W);
    if (W.gap && metric !== "mem") r.values = r.values.map((v, i) => (i > 70 ? null : v));
    then(r.values, r.max);
  };
  // the readings are on their way for a moment, as from a server
  if (swift) give();
  else setTimeout(() => on && give(), calm() ? 0 : 420);
  const beat = () => {
    if (!on) return;
    if (!document.hidden && !gone) give();
    setTimeout(beat, 1000);
  };
  setTimeout(beat, 1000 - (performance.now() % 1000));
  return () => {
    on = false;
  };
};
// ------------------------------------------------------------------ pushes, as the phone shows them
const PUSHES = [
  [["phone", "b", "Claude, laptop asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"], ["bell", "d", "Media is down", "3 min ago", "Connection refused.", "/apps/media"], ["bell", "c", "Notes is up again", "08:04", "It was down for 3 minutes.", "/apps/notes"]],
  [["phone", "b", "Claude, laptop asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"]],
  [["match", "g", "Claude, laptop's root window ended", "now", "It ran 14 commands. They are in Logs.", "/server/logs"], ["match", "a", "Claude, laptop's root ends in 10 minutes", "10 min ago", "It runs as root on this server until then.", "/mcp-sessions"]],
  [["bell", "b", "2 apps did not come back", "now", "Media and Radio are still down, 10 minutes after the reboot.", "/"]],
  [["lock", "c", "Five wrong passcodes", "now", "moi waits 30 seconds before the next one. If that was not you, look who is signed in.", "/settings/devices"]],
];
/** On a phone they wait on the lock screen, on a computer at the top right; a press on one leads to its page. */
const lockScreen = (which) => {
  $(".lockscreen,.pushes")?.remove();
  const e = document.createElement("div"), wide = isWide();
  const all = PUSHES[which].map(([n, v, t, w, x, go]) => `<button class="card row r push" data-to="${go}">${small(n, v)}<div class="grow"><div class="ml"><b>${t}</b><span class="quiet small">${w}</span></div><span class="small">${x}</span></div></button>`).join("");
  e.className = wide ? "pushes" : "lockscreen";
  e.innerHTML = wide ? all : `<div class="ringer">${one("phone", "a", 470, { cell: 5.6, fit: 0.98, cy: 0.52 })}</div><div class="lock-time"><b>Thursday 24 December</b><div class="serif">9:41</div></div><div class="list">${all}</div>`;
  $("#stage").append(e);
  prints(e).forEach(rest);
  const c = $(".ringer canvas", e);
  if (c) develop(c);
  rows(e, 300);
  soon(1500, () => c?.isConnected && ring(c));
  e.addEventListener("click", (x) => {
    const b = x.target.closest(".push");
    if (!b) return;
    mv(e, wide ? [{ transform: "none", opacity: 1 }, { transform: "translateX(40px)", opacity: 0 }] : [{ opacity: 1 }, { opacity: 0 }], 260, 0, "ease-in", { fill: "forwards" });
    after(calm() ? 0 : 260, () => e.remove());
    app.go(b.dataset.to);
  });
};
const banner = (p) => {
  const e = document.createElement("div");
  e.className = "banner card row";
  e.innerHTML = `${small(p.icon, p.inks)}<div class="grow"><div class="ml"><b>${esc(p.title)}</b><span class="quiet small">${esc(p.at)}</span></div><span class="small">${esc(p.words)}</span></div>`;
  $("#stage").append(e);
  prints(e).forEach(rest);
  mv(e, [{ transform: "translateY(-130%)" }, { transform: "none" }], 460, 0, SPRING);
  after(3600, () => {
    mv(e, [{ transform: "none" }, { transform: "translateY(-130%)" }], 260, 0, "ease-in", { fill: "forwards" });
    after(calm() ? 0 : 260, () => e.remove());
  });
};

// ------------------------------------------------------------------ a journey's server and page
const KEYS = () => Object.keys(sessionStorage).filter((k) => k.startsWith("moi/demo:") && !/:(folded|stopped|open)$/.test(k));
const forgets = () => {
  try {
    KEYS().forEach((k) => sessionStorage.removeItem(k));
  } catch {
    /* a browser that keeps nothing */
  }
};
/** Whether it is night here, as whoever watches had it before a journey changed it. */
let theirs = null;
const classes = document.documentElement.classList;
const wears = (is) => {
  classes.toggle("dark", is === "dark");
  classes.toggle("light", is === "light");
  edges(is ? is === "dark" : null);
};
/** Another server, as fresh as the first, and nothing of the one before. */
const clean = () => {
  turn++;
  W = fresh();
  W.pushes = banner;
  calls = feeds = null;
  gone = out = false;
  began = performance.now();
  forgets();
  Object.assign(app.ui, { choice: { range: 1, mcp: 0, logs: 0, window: 0, root: 1 }, denying: null, approval: null, shown: null, saved: null, lost: null, stopped: false, unlocked: true, again: true, away: null, after: null, token: null, chosen: null, broke: null, change: null, standalone: false });
  $$(".lockscreen,.pushes,.banner,.opening,.gate-out,.locked,.over-page", document.body).forEach((e) => e.remove());
  $$("#stage,#rail").forEach((e) => (e.inert = false));
  $$("#stage>.lost").forEach((e) => e.remove());
  quiet();
  classes.remove("away");
};
/** Begins with a server as `set` leaves it, on the page `at`. */
const sets = async (J) => {
  await fetches(opened);
  shuts(true);
  sign?.remove();
  clean();
  J?.set?.(W);
  out = !!J?.out;
  app.ui.device = isWide() ? "computer" : "iPhone";
  app.ui.there = await instance();
  if (W.asks || J?.asks) asksFirst();
  if (J?.opens) return $$("#stage>.view").forEach((e) => e.remove());
  await app.start(J?.at || "/");
};
/** Terminal asks who is there. */
const asksFirst = () => (app.ui.unlocked = false);
/** What a moment can do beside the hand: the server's side of things, and what the world does. */
const does = (still) => ({
  isWide,
  world: { app: (id) => fresh().apps.find((a) => a.id === id), apps: () => fresh().apps },
  change: (how) => {
    if (!still()) return;
    how(W);
    if (W.asks) (asksFirst(), (W.asks = null));
    sends();
  },
  /** A link is opened, or a push: the page it leads to. */
  open: async (to, how, { fresh: anew } = {}) => {
    // on a device that has nothing of it yet
    if (anew) (forgets(), $$("#stage>.view").forEach((e) => e.remove()));
    how?.(W);
    if (W.approval) W.approval = { ...W.approval };
    app.ui.approval = null;
    app.ui.stopped = false;
    if (W.away) gone = true;
    out = false;
    app.ui.there = await instance();
    await app.start(to);
  },
  /** The television is switched on, and its stars open onto the page. */
  film: async () => void (await app.opens(() => app.start("/"))),
  home: () => $('.view:last-of-type [data-go="/"]')?.click(),
  signsOut: async (how) => {
    how?.(W);
    out = true;
    app.tells.out();
  },
  locks: async () => void (await app.gate()).lock(),
  confirm: async () => {
    await pause(500);
    if ($(".sheet [data-pad]")) return keysOf("402711");
    $(".sheet .btn.red,.sheet .btn.k")?.click();
    await goneFrom(".sheet");
  },
  lose: ({ off = false } = {}) => {
    gone = true;
    W.off = off;
    tell.lost(seconds() - 65);
  },
  find: () => again(),
  breaks: (is = true) => {
    W.broken = is;
    sends();
  },
  newer: () => {
    W.build = "newer";
    app.tells.here();
  },
  lock: lockScreen,
  /** What the server does later. */
  at: soon,
  /** So many minutes nobody looked. */
  passes: (minutes) => (began -= minutes * 60000),
  push: (which) => banner(Object.fromEntries(["icon", "inks", "title", "at", "words"].map((k, i) => [k, PUSHES[which][0][i]]))),
  cut: (why) => dispatchEvent(new CustomEvent("moi:cut", { detail: why })),
  types: (words) => dispatchEvent(new CustomEvent("moi:types", { detail: words })),
  jump: (m) => {
    const go = (a) => (W.jump = Object.fromEntries(Object.entries(m).map(([k, v]) => [k, v * a])));
    go(1);
    soon(3000, () => go(0.4));
    soon(4200, () => go(0));
  },
  /** A session with root goes on with its work. */
  commands: async () => {
    for (const command of ["docker ps --format '{{.Names}}'", "df -h /", "uptime"]) {
      await pause(1500);
      if (!still()) return;
      feeds = [...feeds.map((x) => ({ ...x, running: false })), { id: feeds.length, command, at: seconds(), exit: 0, running: true }];
      sends();
    }
  },
  /** Terminal asks who is there, as it does the first time. */
  asks: asksFirst,
  /** It was opened from the Home Screen. */
  installed: () => (app.ui.standalone = !isWide()),
  /** In Safari on an iPhone moi says once that it can be an app on the Home Screen. */
  safari: () => say("home", MSG.home()),
  /** One app after another answers, but the first. */
  boots: async () => {
    for (const i of [2, 1, 3, 5]) {
      await pause(750);
      if (!still()) return;
      W.apps[i].state = "up";
      sends();
    }
  },
});
/** The same for one state alone, which a test looks at, with a server that answers at once; gives what a moment
 * has beside the hand. */
export const stands = async (J) => {
  swift = true;
  await sets(J);
  return does(() => true);
};
const keysOf = async (digits) => (await fetches(app.part("./hand.js"))).keys(digits);

// ------------------------------------------------------------------ the sign, and the list
let sign = null, list = null;
const left = () => JSON.parse(store("stopped") || "null");
/** The sign at the head of the page: this is the demo, and the ways on. */
const signs = () => {
  sign?.remove();
  sign = document.createElement("div");
  sign.className = "demo-sign";
  sign.dataset.over = "";
  sign.setAttribute("role", "region");
  sign.setAttribute("aria-label", "The demo");
  sign.innerHTML = `<span>Demo</span><button type="button" class="lists" aria-expanded="${!!list}">${list ? "Close" : "Journeys"}</button><button type="button" class="exit">Exit</button>`;
  $(".lists", sign).addEventListener("click", () => (list ? shuts() : lists()));
  $(".exit", sign).addEventListener("click", () => {
    forgets();
    location.href = "/";
  });
  document.body.append(sign);
};
const lists = () => {
  const was = left();
  list = document.createElement("section");
  list.className = "demo-list";
  list.dataset.over = "";
  list.tabIndex = -1;
  list.setAttribute("aria-label", "Journeys");
  list.innerHTML = `<h1>Journeys</h1><p class="quiet">All of moi, as you would come by it. They play by themselves. Touch the page, and it stands still.</p><button type="button" class="btn b k" data-j="0">Play all</button>${was ? `<button type="button" class="btn b" data-j="${was.journey}" data-part="${was.part}">Go on with ${was.journey + 1}, ${esc(JOURNEYS[was.journey].name)}</button>` : ""}<ol>${JOURNEYS.map((j, i) => `<li><button type="button" data-j="${i}"><b class="serif">${i + 1}</b><span><b class="serif">${esc(j.name)}</b><small>${esc(j.about)}</small></span></button></li>`).join("")}</ol>`;
  list.addEventListener("click", (e) => {
    const b = e.target.closest("[data-j]");
    if (!b) return;
    shuts(true);
    sign.remove();
    player.start(+b.dataset.j, +(b.dataset.part || 0));
  });
  list.addEventListener("keydown", (e) => e.key === "Escape" && shuts());
  document.body.append(list);
  mv(list, [{ opacity: 0, translate: "0 -22px" }, { opacity: 1, translate: "none" }], 260);
  signs();
  list.focus({ preventScroll: true });
};
const shuts = (now) => {
  const l = list;
  list = null;
  if (!l) return;
  mv(l, [{ opacity: 1 }, { opacity: 0, translate: "0 -14px" }], 160, 0, "ease-in", { fill: "forwards" });
  after(calm() || now ? 0 : 160, () => l.remove());
  if (!now) signs();
};
let opened = null, ready = null, styled = null;
/** The app hands itself over: from here on its pages come from this tab. */
export const begin = async (a) => {
  wind();
  opened = new Promise((ok) => (ready = ok));
  const sheet = document.createElement("link");
  sheet.rel = "stylesheet";
  sheet.href = new URL("./demo.css", import.meta.url).href;
  styled = new Promise((ok) => (sheet.onload = sheet.onerror = ok));
  document.head.append(sheet);
  Object.defineProperty(navigator, "onLine", { configurable: true, get: () => !W.off });
  app = a;
  began = performance.now();
  W.pushes = banner;
  const begins = (J) => {
    theirs ??= classes.contains("dark") ? "dark" : classes.contains("light") ? "light" : "";
    wears(J.night ? "dark" : "light");
    return sets(J);
  };
  /** What is fetched only when it is needed is fetched before the first one: a jump waits for nothing. */
  let all = null;
  const fetched = () => (all ??= Promise.all([a.gate(), a.part("./terminal.js"), a.part("./way.js")]).then(([, t]) => t.ready?.()));
  using(async (J) => (await fetches(fetched()), begins(J)), does, async (was, all) => {
    wears(theirs);
    theirs = null;
    store("stopped", was ? JSON.stringify(was) : "null");
    app.redraw();
    signs();
    if (all) lists();
  }, (is) => {
    watch({ seen: is });
    if (is) app.redraw();
  });
};
/** The first page is there: whoever came to watch chooses what. */
export const begun = async () => {
  // without its style the sign would stand beside the page, and make it narrow
  await styled;
  ready();
  signs();
};
