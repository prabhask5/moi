/* The demo: the same app on an invented server in this tab (world.js), and journeys that show all of it
   (journeys.js, player.js). ARCHITECTURE.md § The app (The demo). It asks the server for nothing but its own
   files, which are all under /demo. */
import { $, $$, after, develop, edges, mv, pause, prints, ring, rows, SPRING, calm } from "./moves.js";
import { rest, watch } from "./dots.js";
import { APPROVAL, START, answers, fresh, numbersAt, readings } from "./world.js";
import { fetches, wind } from "./clock.js";
import { away as goneFrom, isWide } from "./hand.js";
import { using } from "./player.js";
import { small, one } from "./parts.js";
import { MSG, quiet, say } from "./messages.js";
import { esc } from "./words.js";
import { Shell } from "./shell.js";
import { CODE, make } from "./sign.js";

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
/** Its container runs: one that answers wrongly runs, too. */
const runs = (a) => a.state !== "stopped" && !(a.state === "down" && /refused/.test(a.why || "refused"));
let checking = true;
/** What has run out is over: a question, a window, a session, a link. */
const ages = () => {
  const now = seconds(), on = (x) => !(x.until && x.until <= now), a = W.approval;
  if (a?.state === "waits" && !on(a)) a.state = "expired";
  W.needs = W.needs.filter(on);
  for (const k of ["windows", "grants"]) W.mcp[k] = W.mcp[k].filter(on);
};
const copy = () => {
  ages();
  const D = structuredClone({ ...W, looked: seconds() - 20, approval: undefined, setup: undefined, pushes: undefined });
  // what doesn't run takes no memory and no processor
  const still = D.apps.filter((a) => a.containers && !runs(a)), off = still.filter((a) => a.state === "down"), m = D.metrics;
  for (const a of still) a.memory = a.cpu = null;
  for (const k of ["by_memory", "by_cpu"]) m[k] = m[k].filter(([name]) => !still.some((a) => a.name === name));
  const s = m.checks.find((c) => c.name === "Services");
  if (s && still.length) s.says = `${34 - still.length} of ${34 - still.length} run`;
  if (s && off.length) Object.assign(s, { state: "down", says: `${34 - still.length} of ${34 - still.length + off.length} run`, why: `${off[0].id} is not running` });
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
export const instance = async () => ({ name: "moi", version: W.settings.version, api_version: 1, now: seconds(), configured: !W.setup, passcode: W.settings.passcode && { digits: 6, wait_until: W.until > seconds() ? W.until : null }, passkeys: W.settings.passkeys.length > 0, pages: W.pages, demo: true, push_key: null, proof: ["passcode"], build: W.build });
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
  ages();
  return structuredClone(W.approval);
};
const COMMANDS = [["docker compose -f /opt/apps/photos/compose.yml logs --tail 50", 1], ["systemctl restart photos", 1], ["curl -sI localhost:2342", 0], ["journalctl -u moi --since -10m", 0], ["du -sh /opt/apps/photos/cache", 0]];
let feeds = null;
export const feed = async (grant, kind) => {
  const none = !W.mcp.windows.find((w) => w.grant === grant && w.kind === kind)?.changes;
  if (kind === "root") return (feeds ??= none ? [] : COMMANDS.map(([command], i) => ({ id: i, command, at: START - 300 + i * 60, exit: 0, running: i === COMMANDS.length - 1 })));
  if (none) return [];
  return [
    { id: 1, icon: "tag", inks: "a", command: "route add photos", at: START - 19 * 60, note: "1 change", undo: "c41d" },
    { id: 2, icon: "bell", inks: "e", command: "monitors sync", at: START - 15 * 60, note: "1 change", undo: "c2d0" },
    { id: 3, icon: "loupe", inks: "h", command: "check", at: START, running: seconds() < START + 40, note: seconds() < START + 40 ? "" : "read" },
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
export const signout = async (everywhere) => {
  if (everywhere) W.settings.devices = W.settings.devices.filter((d) => d.here);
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
  const mine = W.settings.ringing.find((d) => d.here);
  if (mine) Object.assign(mine, { last: seconds(), rings: true });
  else W.settings.ringing.unshift({ id: "here", name: app.ui.device === "computer" ? "Mac" : app.ui.device, here: true, last: seconds(), rings: true });
  sends();
  return 1.2;
};
export const hush = async () => {
  await here(pause(calm() ? 0 : 400));
  W.settings.here_rings = false;
  W.settings.ringing = W.settings.ringing.filter((d) => !d.here);
  sends();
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
    // what doesn't run is not measured, and what is down doesn't answer
    const a = of && W.apps.find((x) => x.id === of);
    if (a && (!runs(a) || (metric === "ping" && ["down", "unwatched"].includes(a.state)))) r.values[r.values.length - 1] = null;
    then(r.values, r.max);
  };
  // the readings are on their way for a moment, as from a server
  if (swift) give();
  else setTimeout(() => on && give(), calm() ? 0 : 420);
  const beat = () => {
    if (!on) return;
    if (!document.hidden && !gone) {
      if (!of && !swift) tell.reads?.(numbersAt(Math.floor(performance.now() / 1000), W));
      give();
    }
    setTimeout(beat, 1000);
  };
  setTimeout(beat, 1000 - (performance.now() % 1000));
  return () => {
    on = false;
  };
};
// ------------------------------------------------------------------ pushes, as the phone shows them
const PUSHES = [
  [["phone", "b", "Claude, checks asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"], ["bell", "d", "Media is down", "3 min ago", "Connection refused.", "/apps/media"], ["bell", "c", "Notes is up again", "08:04", "It was down for 3 minutes.", "/apps/notes"]],
  [["phone", "b", "Claude, checks asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"]],
  [["match", "g", "Claude, laptop's root window ended", "now", "It ran 14 commands. They are in Logs.", "/server/logs"], ["match", "a", "Claude, laptop's root ends in 10 minutes", "10 min ago", "It runs as root on this server until then.", "/mcp-sessions"]],
  [["bell", "b", "Media did not come back", "now", "Media is still down, 10 minutes after the reboot.", "/"]],
  [["phone", "a", "New sign-in", "now", "Chrome on Windows signed in to moi. If that was not you, sign it out in Settings.", "/settings/devices"], ["lock", "c", "Wrong passcodes", "2 min ago", "5 wrong tries. moi waits longer after each one more. Your devices and passkeys go on working.", "/settings/devices"]],
  [["bell", "d", "Media is down", "now", "Connection refused.", "/apps/media"], ["bell", "c", "Notes is up again", "08:04", "It was down for 3 minutes.", "/apps/notes"]],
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
const KEYS = () => Object.keys(sessionStorage).filter((k) => k.startsWith("moi/demo:") && !/:(dot|folded|stopped|open|night|live)$/.test(k));
const forgets = () => {
  try {
    KEYS().forEach((k) => sessionStorage.removeItem(k));
  } catch {
    /* a browser that keeps nothing */
  }
};
/** Night or day as whoever watches has it, before a journey shows how it is changed: `night` as this tab keeps it. */
let theirs = null;
const classes = document.documentElement.classList;
const wears = () => {
  if (theirs === null) return;
  store("night", theirs);
  classes.toggle("dark", theirs === "on");
  classes.toggle("light", theirs === "off");
  edges(theirs ? theirs === "on" : null);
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
/** On a computer this device is the computer. */
const named = () => {
  if (!isWide()) return;
  W.settings.devices[0].name = "Safari on Mac";
  W.settings.ringing.forEach((d) => (d.here = d.id === "mac"));
};
/** Begins with a server as `set` leaves it, on the page `at`. */
const sets = async (J) => {
  await fetches(opened);
  sign.hides();
  clean();
  named();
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
    how(W, seconds());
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
    if ($(".sheet [data-pad]")) return keysOf(CODE);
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
      W.mcp.calls.unshift({ id: `r${feeds?.length || 0}`, icon: "match", inks: "g", command, at: seconds(), who: "Claude, laptop", note: "root" });
      feeds = [...(feeds || []).map((x) => ({ ...x, running: false })), { id: feeds?.length || 0, command, at: seconds(), exit: 0, running: true }];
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

// ------------------------------------------------------------------ the sign, and the way out
const leaves = () => {
  try {
    ["dot", "folded", "stopped", "open", "night", "live"].forEach((k) => sessionStorage.removeItem(`moi/demo:${k}`));
  } catch {
    /* a browser that keeps nothing */
  }
  forgets();
  location.href = "/";
};
const sign = make({ store, exit: leaves });
/** The row in Settings that leads into the demo: from inside it, to its sign. */
export const demo = () => sign.opens();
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
  // iOS blurs what is right under the clock of an app on the Home Screen
  if (a.ui.standalone) document.body.style.setProperty("--strip", "34px");
  // Terminal's page asks who is there before it is one, and moi waits for that
  const first = new MutationObserver(() => $("[data-pad]", document.body) && !$(".opening") && (first.disconnect(), begun()));
  first.observe(document.body, { childList: true, subtree: true });
  Object.defineProperty(navigator, "onLine", { configurable: true, get: () => !W.off });
  app = a;
  began = performance.now();
  W.pushes = banner;
  named();
  // a server says by itself when something has run out
  setInterval(() => {
    const was = JSON.stringify([W.needs.length, W.mcp.windows.length, W.mcp.grants.length, W.settings.link?.until > seconds(), W.approval?.state]);
    ages();
    // what ran in the write window has ended
    if (checking && seconds() >= START + 40) ((checking = false), tell?.moved?.());
    if (was !== JSON.stringify([W.needs.length, W.mcp.windows.length, W.mcp.grants.length, W.settings.link?.until > seconds(), W.approval?.state])) (sends(), tell?.moved?.());
  }, 1000);
  const begins = (J) => {
    theirs ??= classes.contains("dark") ? "on" : classes.contains("light") ? "off" : "";
    wears();
    return sets(J);
  };
  /** What is fetched only when it is needed is fetched before the first one: a jump waits for nothing. */
  let all = null;
  const fetched = () => (all ??= Promise.all([a.gate(), a.part("./terminal.js"), a.part("./way.js")]).then(([, t]) => t.ready?.()));
  using(async (J) => (await fetches(fetched()), begins(J)), does, async (was, all) => {
    wears();
    theirs = null;
    store("stopped", was ? JSON.stringify(was) : "null");
    // ended before its first page was there: the page comes without the film
    if ($("#stage > .view")) app.redraw();
    else {
      $(".opening")?.remove();
      await app.start("/");
    }
    sign.shows(all);
  }, (is) => {
    watch({ seen: is });
    if (is) app.redraw();
  });
};
/** The first page is there, or what asks before it: whoever came to watch chooses what. */
export const begun = async () => {
  if (!ready) return;
  const go = ready;
  ready = null;
  // without its style the sign would stand beside the page, and make it narrow
  await styled;
  // nothing lies over the television while it plays
  if ($(".opening"))
    await new Promise((ok) => {
      const seen = new MutationObserver(() => !$(".opening") && (seen.disconnect(), ok()));
      seen.observe(document.body, { childList: true });
    });
  sign.shows();
  go();
};
