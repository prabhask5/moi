/* The demo: the same app on an invented server in this tab (world.js), with a bar that shows every
   screen, state and movement (scenes.js). ARCHITECTURE.md § The app (The demo). It asks the server for
   nothing but its own files, which are all under /demo. */
import { $, $$, after, develop, mv, pace, pause, prints, ring, rows, SPRING, calm } from "./moves.js";
import { rest } from "./dots.js";
import { APPROVAL, START, answers, fresh, readings } from "./world.js";
import { GROUPS, SCENES } from "./scenes.js";
import { small, one } from "./parts.js";
import { esc } from "./words.js";
import { Shell } from "./shell.js";

let app = null, W = fresh(), scene = null, turn = 0, began = performance.now(), rate = 1, held = 0, calls = null, tell = null;
const store = (k, v) => {
  try {
    if (v === undefined) return sessionStorage.getItem(`moi/demo:${k}`);
    sessionStorage.setItem(`moi/demo:${k}`, v);
  } catch {
    /* a browser that keeps nothing: the choice lasts as long as the page */
  }
  return null;
};
export const now = () => (START + 10) * 1000 + held + (performance.now() - began) * rate;
const seconds = () => Math.floor(now() / 1000);
const copy = () => structuredClone({ ...W, looked: seconds() - 20, approval: undefined, setup: undefined, pushes: undefined });
const sends = () => tell && !W.stopped && !gone && tell.take(copy());
let gone = false;
/** A timer of this scene: another scene stops it. */
const soon = (ms, then) => {
  const t = turn;
  return after(ms, () => t === turn && then());
};
/** What a scene that is over still waited for never comes. */
const here = async (what) => {
  const t = turn, r = await what;
  return t === turn ? r : new Promise(() => {});
};
const act_ = () => (calls ??= answers({ W: () => W, sends, after: soon, now: seconds }));

// ------------------------------------------------------------------ what the app asks its server
export const state = async () => {
  if (scene?.out && !W.in) throw { signin: true, again: true };
  if (W.stopped) throw { stopped: true };
  if (W.away) throw { away: true };
  return copy();
};
export const act = async (what, about) => {
  if (W.refuses) throw Object.assign(new Error(W.refuses), { title: "Not now" });
  return here(act_()(what, about));
};
/** Face ID, as the phone takes for it. */
export const prove = () => here(pause(calm() ? 0 : 1780).then(() => ({ demo: true })));
export const approval = async (id) => {
  if (scene?.slow) await here(pause(scene.slow));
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
export const listen = (t) => (tell = t);
export const again = () => {
  gone = W.away = false;
  sends();
};
export const signin = async () => {
  W.in = true;
};
export const signout = async () => {
  W.in = false;
  scene = { ...scene, out: true };
};
export const pin = async (typed) => {
  if (typed === "123456") return void (W.in = true);
  W.wrong = (W.wrong || 0) + 1;
  throw W.wrong >= 5 ? { left: 0, locked: seconds() + 900 } : { left: 5 - W.wrong };
};
export const key = async () => {
  await here(pause(calm() ? 0 : 900));
  W.in = true;
};
export const rings = async () => {
  await here(pause(calm() ? 0 : 1100));
  banner({ icon: "phone", inks: "a", title: "moi", words: "This is the test. It works.", at: "now" });
  Object.assign(W.settings, { here_rings: true, none_rings: false });
  sends();
  return 1.2;
};
export const grant = async (g) => {
  if (!g) return app.go("/mcp-sessions");
  W.in = true;
  W.mcp.grants.unshift({ id: "added", name: g.name, level: g.level, server: g.server === "real" ? "real" : g.server, until: seconds() + g.days * 86400 + 60 });
  tell ??= app;
  app.ui.byPin = false;
  await app.start("/mcp-sessions");
};
export const pairing = async () => ({ id: "p1", name: "moi for iPhone", state: "asks", signs: ["phone", "bell", "key", "door", "bulb", "safe"] });
export const shell = async (how) => new Shell(how, W);
/** What a page needs that nobody is signed in for. */
export const before = async (to, ui) => {
  if (to.name === "setup") ui.setup = { step: 2, until: START + 710, ...(W.setup || {}) };
  if (to.name === "adding") ui.grant = { app: "Claude", name: "Claude, laptop", level: 2, servers: ["real", "Test server 1"], server: 0, days: [1, 7, 30], first: [2, 2, 1, 1], until: 1 };
  if (to.name === "pin") ui.pin.locked = W.locked;
};
/** A metric's readings, and a new one every second while it is shown. */
export const graph = (metric, range, of, then) => {
  let on = true;
  const give = () => {
    const r = readings(metric, range, of, Math.floor(performance.now() / 1000), W);
    if (W.gap && metric !== "mem") r.values = r.values.map((v, i) => (i > 70 ? null : v));
    then(r.values, r.max);
  };
  give();
  const beat = () => {
    if (!on) return;
    if (!document.hidden && !gone) give();
    setTimeout(beat, 1000 / rate);
  };
  setTimeout(beat, 1000 - (performance.now() % 1000));
  return () => {
    on = false;
  };
};
export const demo = () => (location.href = "/demo/end");

// ------------------------------------------------------------------ pushes, as the phone shows them
const PUSHES = [
  [["phone", "b", "Claude, laptop asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"], ["bell", "d", "Media is down", "3 min ago", "Connection refused.", "/apps/media"], ["bell", "c", "Notes is up again", "08:04", "It was down for 3 minutes.", "/apps/notes"]],
  [["phone", "b", "Claude, laptop asks", "now", "Remove the public name photos: 3 changes. Tap to see them.", "/approve/photos"]],
  [["match", "g", "Claude, laptop's root window ended", "now", "It ran 14 commands. They are in Logs.", "/server/logs"], ["match", "a", "Claude, laptop's root ends in 10 minutes", "10 min ago", "It runs as root on this server until then.", "/mcp-sessions"]],
  [["bell", "b", "2 apps did not come back", "now", "Media and Radio are still down, 10 minutes after the reboot.", "/"]],
  [["lock", "c", "moi's PIN is locked", "now", "5 wrong tries: it is locked for 15 minutes. If that was not you, end every session.", "/mcp-sessions"]],
];
const lockScreen = (which) => {
  $(".lockscreen")?.remove();
  const e = document.createElement("div");
  e.className = "lockscreen";
  e.innerHTML = `<div class="ringer">${one("phone", "a", 470, { cell: 5.6, fit: 0.98, cy: 0.52 })}</div><div class="lock-time"><b>Thursday 24 December</b><div class="serif">9:41</div></div><div class="list">${PUSHES[which].map(([n, v, t, w, x, go]) => `<button class="card row r push" data-to="${go}">${small(n, v)}<div class="grow"><div class="ml"><b>${t}</b><span class="quiet small">${w}</span></div><span class="small">${x}</span></div></button>`).join("")}</div>`;
  $("#stage").append(e);
  prints(e).forEach(rest);
  const c = $(".ringer canvas", e);
  develop(c);
  rows(e, 300);
  soon(1500, () => c.isConnected && ring(c));
  e.addEventListener("click", (x) => {
    const b = x.target.closest(".push");
    if (!b) return;
    mv(e, [{ opacity: 1 }, { opacity: 0 }], 260, 0, "ease-in", { fill: "forwards" });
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

// ------------------------------------------------------------------ playing a scene
/** What a scene plays with: a hand that taps what it finds by its words, and the server's side of things. */
const hands = (t) => {
  const here = () => t === turn, seen = () => $(".view:last-of-type .over-page:last-child") || $("#stage");
  const press = async (find) => {
    for (let i = 0; i < 40 && here(); i++) {
      const all = find(), b = all.find((x) => x.getClientRects().length && !x.closest("[inert]") && !x.disabled);
      if (b) {
        const s = b.closest(".scroll");
        if (s) {
          const r = b.getBoundingClientRect(), bottom = innerHeight - 150;
          if (r.bottom > bottom || r.top < 130) {
            s.scrollBy({ top: r.top - innerHeight / 2, behavior: calm() ? "auto" : "smooth" });
            await pause(500);
          }
        }
        if (here()) {
          touched(b);
          await pause(160);
          b.click();
        }
        return;
      }
      await pause(100);
    }
  };
  return {
    rest: async (ms) => {
      await pause(ms);
      if (!here()) await new Promise(() => {});
    },
    tap: (words) => press(() => $$("button,[data-go]", seen()).filter((b) => b.textContent.trim().startsWith(words))),
    press: (what) => press(() => $$(what, seen())),
    keys: async (digits) => {
      for (const d of digits) {
        if (!here()) return;
        await press(() => $$(`[data-key="${d}"]`));
        await pause(90);
      }
    },
    write: (what, words) => {
      const f = $(what, $("#stage"));
      if (f) f.value = words;
    },
    types: (words) => dispatchEvent(new CustomEvent("moi:types", { detail: words })),
    cut: (why) => dispatchEvent(new CustomEvent("moi:cut", { detail: why })),
    scroll: (y) => $(".view:last-of-type .scroll")?.scrollBy({ top: y, behavior: calm() ? "auto" : "smooth" }),
    change: (how) => {
      if (!here()) return;
      how(W);
      sends();
    },
    at: (ms, then) => soon(ms, then),
    jump: (m) => {
      const go = (a) => {
        W.jump = Object.fromEntries(Object.entries(m).map(([k, v]) => [k, v * a]));
      };
      go(1);
      soon(4200, () => go(0.4));
      soon(5400, () => go(0));
    },
    lose: () => {
      gone = true;
      // opened while nothing answers, there is no time it was last heard
      if (!W.away) tell.lost(seconds() - 40);
      let s = 7;
      const t = () => {
        if (!gone) return;
        s = s > 1 ? s - 1 : 7;
        tell.tries(s);
        soon(1000, t);
      };
      soon(1000, t);
    },
    find: () => here() && again(),
    commands: async () => {
      const more = ["docker ps --format '{{.Names}}'", "df -h /", "uptime"];
      for (const c of more) {
        await pause(1700);
        if (!here()) return;
        feeds = [...feeds.map((x) => ({ ...x, running: false })), { id: feeds.length, command: c, at: seconds(), exit: 0, running: true }];
        sends();
      }
    },
  };
};
const touched = (b) => {
  if (calm()) return;
  const r = b.getBoundingClientRect(), e = document.createElement("i");
  e.className = "finger-tip";
  e.style.cssText = `left:${r.left + r.width / 2}px;top:${r.top + r.height / 2}px`;
  document.body.append(e);
  mv(e, [{ opacity: 0.55, transform: "scale(.4)" }, { opacity: 0, transform: "scale(1.5)" }], 420, 0, "ease-out", { fill: "forwards" }).onfinish = () => e.remove();
};
/** Play a scene from its beginning: the same fresh server, whatever was played before. */
export const play = async (id) => {
  const next = SCENES.find((s) => s.id === id) || SCENES[0];
  turn++;
  scene = next;
  W = fresh();
  W.pushes = banner;
  calls = null;
  feeds = null;
  gone = false;
  held = 0;
  began = performance.now();
  store("scene", next.id);
  next.set?.(W);
  Object.assign(app.ui, { choice: { range: 1, mcp: 0, logs: 0, window: 0, root: 1 }, denying: null, approval: null, shown: null, lost: null, stopped: false, byPin: false, unlocked: !next.asks, pin: { typed: "", left: 5 }, again: true });
  if (next.asks === "away") app.ui.unlocked = false;
  $$(".lockscreen,.banner,.toast,.opening").forEach((e) => e.remove());
  $$("#stage>.lost").forEach((e) => e.remove());
  const t = turn;
  bar();
  if (next.opens && !calm()) {
    $$("#stage>.view").forEach((e) => e.remove());
    await app.opens(() => app.start(next.at));
  } else await app.start(next.at);
  if (next.lock) lockScreen(next.lock === true ? 0 : next.lock);
  if (t === turn) next.play?.(hands(t));
};
// ------------------------------------------------------------------ the bar
let open = false;
/** Nothing is played: the server as it stands at 09:41, to walk around in. */
const free = async () => {
  await play("home");
  scene = null;
  bar();
};
const bar = () => {
  let e = $("#demo");
  if (!e) {
    e = document.createElement("div");
    e.id = "demo";
    document.body.append(e);
    e.addEventListener("click", pressed);
  }
  e.className = open ? "open" : "";
  e.innerHTML = `<div class="strip"><button data-d="list" aria-expanded="${open}"><b>${scene ? esc(scene.name) : "Demo: nothing here is real"}</b><span>${scene ? esc(scene.note || "Nothing here is real") : "Show me every screen and movement"}</span></button><button data-d="previous" aria-label="The one before">←</button><button data-d="again">Again</button><button data-d="next" aria-label="The next one">→</button><button data-d="leave" aria-label="Leave the demo">✕</button></div>${open ? `<div class="scenes"><div class="how"><button data-d="slow" aria-pressed="${rate < 1}">Slow motion</button><button data-d="less" aria-pressed="${less}">Less motion</button><button data-d="night" aria-pressed="${dark()}">Night</button><button data-d="free" class="${scene ? "" : "on"}">Just look around</button></div>${GROUPS.map(([g, a]) => `<h2>${g}</h2><div>${a.map((s) => `<button data-s="${s.id}" class="${s === scene ? "on" : ""}">${esc(s.name)}</button>`).join("")}</div>`).join("")}</div>` : ""}`;
};
let less = false;
const dark = () => document.documentElement.classList.contains("dark") || (matchMedia("(prefers-color-scheme: dark)").matches && !document.documentElement.classList.contains("light"));
const pressed = (x) => {
  const b = x.target.closest("button");
  if (!b) return;
  const i = SCENES.indexOf(scene), n = SCENES.length;
  if (b.dataset.s) {
    open = false;
    return play(b.dataset.s);
  }
  switch (b.dataset.d) {
    case "list":
      open = !open;
      bar();
      $("#demo .on")?.scrollIntoView({ block: "center" });
      return;
    case "previous":
      return play(SCENES[(i - 1 + n) % n].id);
    case "next":
      return play(SCENES[(i + 1) % n].id);
    case "again":
      return scene ? play(scene.id) : free();
    case "free":
      open = false;
      return free();
    case "slow":
      held = now() - (START + 10) * 1000;
      began = performance.now();
      rate = rate < 1 ? 1 : 0.25;
      pace({ rate });
      break;
    case "less":
      less = !less;
      pace({ less });
      break;
    case "night": {
      const to = !dark(), c = document.documentElement.classList;
      c.toggle("dark", to);
      c.toggle("light", !to);
      app.redraw();
      break;
    }
    case "leave":
      return demo();
    default:
      return;
  }
  bar();
};
/** The app hands itself over: from here on its pages come from this tab. */
export const begin = async (a) => {
  const sheet = document.createElement("link");
  sheet.rel = "stylesheet";
  sheet.href = new URL("./demo.css", import.meta.url).href;
  document.head.append(sheet);
  app = a;
  W.pushes = banner;
  bar();
};
