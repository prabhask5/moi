/* The server of the demo: invented, in this tab, and it does what is asked of it. ARCHITECTURE.md § The
   app (The demo). It answers as the server does, so every page, state and movement of the app is here
   with nothing real behind it. */
import { clamp } from "./dots.js";

const DOMAIN = "example.com";
const when = (h, m, day = 24, month = 11, s = 0) => Math.floor(new Date(2026, month, day, h, m, s).getTime() / 1000);
/** Thursday 24 December, 09:41: when every scene begins. */
export const START = when(9, 41);
const HOURS = (bad = []) => Array.from({ length: 24 }, (_, i) => (bad.includes(i) ? 0 : 1));

// ------------------------------------------------------------------ readings
const RATE = { "1h": 7, "24h": 15, "7d": 11, "30d": 9 }, INDEX = { "1h": 0, "24h": 1, "7d": 2, "30d": 3 };
const noise = (x) => (Math.sin(x) + Math.sin(x * 2.13 + 1.7) * 0.6 + Math.sin(x * 4.7 + 0.4) * 0.34 + Math.sin(x * 9.1 + 2.2) * 0.2) / 2.14;
const SHAPE = {
  mem: { max: 16, base: 9.6, amp: 1.5, seed: 1.3, up: 4.2 },
  cpu: { max: 100, base: 17, amp: 13, seed: 4.1, up: 66 },
  heat: { max: 100, base: 49, amp: 5, seed: 2.9, up: 20 },
  disk: { max: 200, base: 38, amp: 26, seed: 7.7, up: 90 },
  dns: { max: 40, base: 25, amp: 7, seed: 9.4, up: 8 },
  ping: { max: 300, base: 84, amp: 26, seed: 5.5, up: 120 },
  amem: { max: 4, base: 1.6, amp: 0.3, seed: 3.3, up: 1 },
  acpu: { max: 40, base: 5, amp: 4, seed: 6.1, up: 18 },
};
const value = (d, range, x, T, jumps = []) => {
  const r = INDEX[range];
  let v = d.base + d.amp * noise((r === 0 ? x * RATE[range] + T : x * RATE[range]) + d.seed * (r + 1) * 3.1);
  if (r === 1) v += d.amp * 0.8 * Math.sin(x * 6.28 - 1.2);
  if (r === 2) v += d.amp * 0.55 * Math.sin(x * 44);
  for (const j of jumps) v += d.up * j.a * Math.exp(-Math.pow((1 - x) * (r === 0 ? 9 : 40), 2));
  return Math.max(d.max * 0.02, Math.min(d.max * 0.97, v));
};
/** How long ago the readings are read that the numbers of a page begin with. */
const BEGAN = 3.2;
/** What a metric is now: the same at the end of every range, and near what it was when the page began. */
const current = (d, T, jumps = []) => {
  const calm_ = value(d, "1h", 1, T);
  return value(d, "24h", 1, BEGAN) + (calm_ - value(d, "1h", 1, BEGAN)) * (d === SHAPE.dns ? 0 : 0.15) + value(d, "1h", 1, T, jumps) - calm_;
};
/** A reading of a range, that ends where the metric is now. */
const reading = (d, range, x, T, jumps = []) => {
  // the last hour stands as high as the day it ends
  const high = range === "1h" ? value(d, "24h", 1, BEGAN) - value(d, "1h", 1, BEGAN) : 0;
  const off = high + (current(d, T, jumps) - value(d, range, 1, T, jumps) - high) * Math.exp(-(1 - x) * 14);
  return Math.max(d.max * 0.02, Math.min(d.max * 0.97, value(d, range, x, T, jumps) + off));
};
/** The 97 readings of a metric over a range, as they are `T` seconds in. */
export const readings = (metric, range, app, T, W) => {
  let d = SHAPE[metric];
  if (app) {
    const a = W.apps.find((x) => x.id === app), v = metric === "amem" ? a.memory : a.cpu;
    if (metric === "amem" || metric === "acpu") {
      d = { ...d, max: Math.max(v * 2.4, metric === "acpu" ? 8 : 0.4), amp: v * 0.16, base: v };
      d.base += v - value(d, "24h", 1, BEGAN);
    }
  }
  const jumps = W.jump?.[metric] ? [{ a: W.jump[metric] }] : [];
  return { values: Array.from({ length: 97 }, (_, i) => reading(d, range, i / 96, T * 0.075, jumps)), max: d.max };
};
/** The numbers of now, which a server sends every second. */
export const numbersAt = (T, W) => Object.fromEntries(["mem", "cpu", "disk"].map((m) => [m, current(SHAPE[m], T * 0.075, W.jump?.[m] ? [{ a: W.jump[m] }] : [])]));
const last = (m) => value(SHAPE[m], "24h", 1, BEGAN);

// ------------------------------------------------------------------ how it stands
const app = (order, id, name, inks, address, who, memory, cpu, version, day, up24, up30, more = {}) => ({ id, name, order, inks, address, who, memory, cpu, version, day: HOURS(day), up24, up30, containers: 2, backed_up: when(3, 30), up_since: START - 3 * 86400, state: "up", updates: true, muted_until: 1, by: "moi", home: null, next: null, since: null, why: null, down_note: null, busy_words: null, monitor: true, no: [], ...more });
const CHECK = (name, says, up = 1) => ({ name, says, state: "up", up });
const PLAN = [
  { id: "tunnel", icon: "tunnel", what: "Tunnel rule", note: "photos → none", undo: "7f3a" },
  { id: "dns", icon: "sign", what: "DNS record", note: `photos.${DOMAIN} → none`, undo: "91c2" },
  { id: "kuma", icon: "bell", what: "Uptime Kuma", note: "Photos monitor → paused", undo: "0b44" },
];
export const APPROVAL = () => ({
  id: "photos", state: "waits", asks: `Remove the name photos.${DOMAIN}?`, who: "Claude, checks", at: START - 90, until: START + 58 * 60 + 30, lasts: 3600, shown: "demo", command: "route remove photos", window: true,
  why: "it removes something", did: `photos.${DOMAIN} is gone`, changes: PLAN.map((c) => ({ ...c })),
});
/** A command as root: nothing is planned, the whole of it is shown. */
export const AS_ROOT = () => ({
  ...APPROVAL(), asks: "Run a command as root", root: true, window: false, undoable: false, changes: [], where: "the real server", limit: "10 min", did: "The command ran",
  command: "docker exec photos sh -c 'cd /data && find . -name \"*.tmp\" -mtime +7 -print0 | xargs -0 rm -f && du -sh .'", why: "it runs as root on the real server, outside a root window",
});
const NEED = {
  photos: () => ({ id: "photos", kind: "approval", title: `Remove photos.${DOMAIN}`, who: "Claude, checks", until: START + 58 * 60 + 30 }),
  media: () => ({ id: "down-media", kind: "down", app: "media", title: "Media", since: when(9, 38), why: "Connection refused." }),
  github: () => ({ id: "secret-github", kind: "wrong", icon: "envelope", title: "GitHub refuses its secret", note: "devbox can't open pull requests", go: "/server/secrets" }),
  old: () => ({ id: "old-report", kind: "asks", icon: "scissors", title: "An old nightly job still runs", note: "report-old: no app of yours needs it", yes: "Remove it", no: "Keep it", asks: "Remove the old job" }),
};
export const needing = (name) => NEED[name]();
/** A new server, as it stands at 09:41. */
export const fresh = () => ({
  pages: "all", host: `moi.${DOMAIN}`, test: null, up_since: START - 41 * 86400, looked: START - 20, boot: null, terminal_lock: 900,
  needs: [NEED.photos(), NEED.media(), NEED.old()],
  doing: [],
  numbers: { mem: last("mem"), mem_max: 16, cpu: last("cpu"), cores: 4, heat: 48, disk: last("disk"), swap: 0.4, swap_max: 4 },
  apps: [
    app(0, "media", "Media", "b", `media.${DOMAIN}`, "anyone", 2.4, 7, "10.8", [23], 0.998, 0.9996, { state: "down", since: when(9, 38), why: "Connection refused.", down_note: "Its container stopped by itself at 09:38.", busy_words: "Whoever is watching is cut off." }),
    app(1, "photos", "Photos", "a", `photos.${DOMAIN}`, "you", 1.6, 3, "2.3", [], 1, 0.9999, { home: "photos.home", next: "2.4" }),
    app(2, "notes", "Notes", "c", `notes.${DOMAIN}`, "you", 0.9, 1, "1.9", [22], 0.998, 0.9998, { up_since: when(8, 4) }),
    app(3, "recipes", "Recipes", "h", "recipes.home", "home", 0.5, 1, "1.8", [], 1, 0.9998, { next: "1.9", up_since: when(14, 5, 22) }),
    app(4, "radio", "Radio", "d", "radio.home", "home", 0.2, 1, "4.2", [], 1, 1),
    app(5, "code", "Code", "e", `code.${DOMAIN}`, "you", 0.7, 2, "4.9", [], 1, 1),
  ],
  lately: [
    { icon: "safe", inks: "h", what: "Backup made", at: when(3, 30), note: "4 databases, 1.2 GB" },
    { icon: "ticket", inks: "d", what: "Notes 1.8 → 1.9", at: when(3, 12), note: "by moi, at night" },
    { icon: "plug", inks: "c", what: "Recipes started again", at: when(14, 5, 22), note: "it had stopped" },
  ],
  mcp: {
    address: `https://moi.${DOMAIN}/mcp`,
    grants: [
      { id: "laptop", name: "Claude, laptop", level: "write", until: START + 6 * 86400 + 7200 },
      { id: "checks", name: "Claude, checks", level: "exec", until: START + 2 * 86400 + 7200 },
      { id: "phone", name: "ChatGPT, phone", level: "read", until: START + 28 * 86400 + 7200 },
    ],
    windows: [{ grant: "laptop", kind: "write", name: "Claude, laptop", from: START - 2880, until: START + 11520, changes: 2, why: "when you approved the removal of albums" }],
    calls: [
      ["bell", "e", "monitors sync", when(9, 26), "Claude, laptop", "1 change"], ["tag", "a", "route add photos", when(9, 22), "Claude, laptop", "1 change"], ["loupe", "h", "status", when(8, 55), "ChatGPT, phone", "read"], ["tag", "c", "route remove albums", when(8, 52), "Claude, laptop", "you said yes"],
      ["match", "g", "incus list", when(8, 31), "Claude, checks", "root"], ["computer", "d", "clean", when(8, 30), "Claude, checks", "read"], ["safe", "a", "backup --dry-run", when(8, 2), "Claude, laptop", "read"], ["door", "g", "firewall status", when(7, 58), "Claude, laptop", "read"], ["loupe", "f", "audit", when(7, 40), "ChatGPT, phone", "read"], ["box", "c", "updates", when(7, 31), "Claude, laptop", "read"],
    ].map(([icon, inks, command, at, who, note], i) => ({ id: `c${i}`, icon, inks, command, at, who, note })),
  },
  metrics: {
    source: "beszel", warm: 75, disks: [{ name: "System", used: 118e9, size: 480e9 }, { name: "Media", used: 2.9e12, size: 4e12 }],
    by_memory: [["Media", 2.4], ["Photos", 1.6], ["Notes", 0.9], ["Code", 0.7], ["Recipes", 0.5], ["Radio", 0.2]], by_cpu: [["Media", 7], ["Photos", 3], ["Code", 2], ["Notes", 1]],
    checks: [CHECK("Resources", "memory, processor, heat"), CHECK("Storage", "every disk, room and health"), CHECK("Services", "34 of 34 run", 0.998), CHECK("Tunnel", "names from outside")],
  },
  backups: {
    last: when(3, 30), size: 1.2e9, databases: 4, away: true, kept: "7 days, 4 weeks, 12 months", next: when(3, 30, 25), running: null, failed: null,
    runs: [{ at: when(3, 30), size: 1.2e9, took: 48 }, { at: when(3, 30, 23), size: 1.2e9, took: 51 }, { at: when(3, 30, 22), size: 1.1e9, took: 47 }],
    checks: [{ ...CHECK("Backup", "made every night"), seldom: true, last: when(3, 30), next: when(3, 30, 25) }, { ...CHECK("Restore test", "a part is brought back, every week"), seldom: true, last: when(5, 30, 20), next: when(5, 30, 27) }],
  },
  adguard: { state: "works", blocked_share: last("dns") / 100, blocked: Math.round((239 * last("dns"))), questions: 23900, answers: 12, devices: 14, most: [["ads.example.com", 812], ["track.example.net", 640], ["pixel.example.org", 388], ["stats.example.com", 201]], checks: [CHECK("AdGuard DNS", "asked every minute")] },
  secrets: {
    list: [["github", "GitHub", "devbox"], ["cloudflare", "Cloudflare", "names, tunnel, backups"], ["adguard", "AdGuard", "names at home"], ["kuma", "Uptime Kuma", "monitors"], ["beszel", "Beszel", "metrics"], ["email", "E-mail", "alerts"]].map(([id, name, used_by]) => ({ id, name, used_by, state: "works", since: null, never: false, replace: { title: `A new ${name} ${id === "github" || id === "cloudflare" ? "token" : "password"}`, why: `Used for ${used_by}.`, label: `${name} ${id === "github" || id === "cloudflare" ? "token" : "password"}`, permissions: id === "github" ? "Contents and pull requests, read and write" : id === "cloudflare" ? "Zone read, DNS edit, Tunnel edit" : "", link: id === "github" ? "https://github.com/settings/personal-access-tokens/new" : null } })),
  },
  logs: {
    today: 5, more: true,
    changes: [
      ["bell", "e", "The monitor of Albums removed", "Albums has no name any more.", "It was asked every minute", null, when(9, 26), "Claude, laptop", "c2d0"],
      ["sign", "a", `photos.${DOMAIN} added`, "It may write without asking.", null, `photos.${DOMAIN} → the container photos, port 2342, behind a sign-in`, when(9, 22), "Claude, laptop", "c41d"],
      ["sign", "c", `albums.${DOMAIN} removed`, "You said yes to it.", `albums.${DOMAIN} → the container albums`, null, when(8, 52), "Claude, laptop, you said yes", "d10e"],
      ["computer", "e", "Devbox in Beszel: paused", "The devbox sleeps (since 22:40), and the hub would call it down while it does.", "Up: the hub asks it every minute", "Paused: the hub does not ask it", when(22, 41, 23), "moi, by itself", null],
      ["ticket", "d", "Notes: 1.8 → 1.9", "A new version was there, and Notes updates by itself.", "notes:latest, 1.8", "notes:latest, 1.9", when(3, 12), "moi, by itself", "8e02"],
      ["scissors", "c", "212 MB of old images removed", "Nothing uses them any more.", "Three images of old versions", null, when(3, 5), "moi, by itself", null],
      ["bell", "b", "Media: muted for 1 hour", "You asked for it in the app.", "It rings when it is down", "Muted for 1 hour", when(20, 14, 23), "you, iPhone", null],
      ["envelope", "h", "AdGuard's secret shown", "You asked for it in the app.", "Kept in moi's secrets", "Shown on this device", when(18, 40, 23), "you, iPhone", null],
    ].sort((a, b) => b[6] - a[6]).map(([icon, inks, what, why, before, after, at, who, undo], id) => ({ id: `c${id}`, icon, inks, what, why, before, after, at, who, undo })),
    jobs: [["Backup", when(3, 30), "48 s", true], ["Updates", when(3, 12), "1 taken, 2 wait for you", true], ["Cleanup", when(3, 5), "212 MB", true], ["Context", when(9, 30), "nothing new", true], ["Certificate", when(4, 0, 21), "61 days left", true], ["Snapshot", when(4, 10, 20), "no answer, worked at the 2nd try", false]].map(([name, at, note, ok]) => ({ name, at, note, ok })),
  },
  devbox: { state: "asleep", since: when(22, 40, 23), version: "1.15.0", next: "1.16.0", next_since: when(6, 0), memory: [3.1 * 1073741824, 8 * 1073741824], disk: [61 * 1073741824, 120 * 1073741824], names: [`dev.${DOMAIN}`], home: ["dev.home"], checks: [CHECK("Devbox", "answers when it is asked"), CHECK("Devbox Updates", "looked for every day")] },
  settings: {
version: document.querySelector("meta[name=version]")?.content || "2", rings_down: true, here_rings: true, none_rings: false, demo: true, passcode: { digits: 6, mark: "demo" },
    ringing: [{ id: "iphone", name: "iPhone", here: true, last: when(9, 38), rings: true }, { id: "mac", name: "MacBook", last: when(21, 10, 23), rings: true }],
    devices: [{ id: "d1", name: "Safari on iPhone", here: true, last: START }, { id: "d2", name: "moi on iPhone", last: START - 240 }, { id: "d3", name: "Chrome on Mac", last: when(18, 0, 23) }],
    tokens: [{ id: "t1", name: "Morning script", starts: "moi_x2Af", last: when(6, 0), this: false }],
    link: { id: "l1", address: `https://server.${DOMAIN}/context/q7Rk2vXw9TfLm4ZpB8sHcA?v=${when(9, 20)}`, made: when(9, 20), until: START + 39 * 60 + 20, read: 2 },
    passkeys: [{ id: "k1", name: "iPhone", made: when(12, 0, 3), used: START - 60 }, { id: "k2", name: "MacBook", made: when(12, 0, 3), used: when(18, 0, 23) }],
  },
});

// ------------------------------------------------------------------ what it does when it is asked
const fail = (message, more = {}) => Promise.reject(Object.assign(new Error(message), more));
/** `W` the server, `sends` what tells the page, `after` a timer that goes at the demo's pace, `now` its clock. */
export const answers = ({ W, sends, after, now }) => {
  /** The name of Photos leads there again once its rule and its record are both back. */
  const gone = new Set(PLAN.slice(0, 2).map((c) => c.undo));
  /** What an undo puts back, by its code. */
  const backs = new Map([
    ["8e02", () => Object.assign(the("notes"), { version: "1.8", next: "1.9" })],
    ["c41d", () => (drop("photos"), Object.assign(the("photos"), { address: "photos.home", who: "home", home: null }))],
    ...PLAN.slice(0, 2).map((c) => [c.undo, () => (gone.delete(c.undo), gone.size || Object.assign(the("photos"), { address: `photos.${DOMAIN}`, who: "you", home: "photos.home" }))]),
  ]);
  const the = (id) => W().apps.find((a) => a.id === id), drop = (id) => (W().needs = W().needs.filter((n) => n.id !== id));
  const log = (icon, inks, what, undo, why = "You asked for it in the app.", who = "you, on this device") => {
    const L = W().logs;
    L.today++;
    L.changes.unshift({ id: `n${L.today}`, icon, inks, what, why, at: now(), who, undo: undo === true ? `u${L.today}` : undo || null });
    W().lately.unshift({ icon, inks, what, at: now(), note: who.startsWith("you") ? "by you" : who.replace(/, you said yes$/, "") });
  };
  /** An app goes away and comes back: each step on its card, a line of dots for how far. */
  const work = (a, kind, steps, ms, end) => {
    Object.assign(a, { state: kind, work: { step: steps[0][0], done: 0 } });
    sends();
    const beat = (t) => {
      if (the(a.id) !== a || a.state !== kind) return;
      const f = clamp(t / ms), s = steps.filter((x) => x[1] <= f).at(-1);
      a.work = { step: s[0], done: f };
      if (f < 1) {
        sends();
        return after(110, () => beat(t + 110));
      }
      after(200, () => {
        // it is up; what was done stays readable for a moment
        Object.assign(a, { state: "up", up_since: now(), muted_until: 1, work: { step: "It runs again", done: 1 } });
        if (a.id === "media") drop("down-media");
        sends();
        after(1350, () => {
          end();
          Object.assign(a, { work: null, since: null });
          sends();
        });
      });
    };
    after(200, () => beat(0));
  };
  const restart = (a) => work(a, "starting", [["Stopping it", 0], ["Starting it", 0.4]], 2200, () => log("plug", "c", `${a.name} restarted`));
  const starts = (a) => work(a, "starting", [["Starting it", 0]], 1500, () => log("plug", "a", `${a.name} started`));
  const update = (a, then) =>
    work(a, "updating", [["Loading it", 0], ["Copying its data", 0.35], ["Starting it", 0.7]], 3400, () => {
      log("ticket", "d", `${a.name} ${a.version} → ${a.next}`, true);
      const was = { version: a.version, next: a.next };
      backs.set(W().logs.changes[0].undo, () => Object.assign(a, was));
      Object.assign(a, { version: a.next, next: null });
      after(420, () => then?.());
    });
  const windowOf = (g, k) => W().mcp.windows.find((w) => w.grant === g && w.kind === k);
  const verbs = {
    "apps restart": ({ app: id }) => restart(the(id)),
    "apps start": ({ app: id }) => starts(the(id)),
    "apps stop": ({ app: id }) => {
      Object.assign(the(id), { state: "stopped", muted_until: 1 });
      if (id === "media") drop("down-media");
      log("plug", "b", `${the(id).name} stopped`, true);
    },
    "updates now": ({ app: id, all }) => {
      if (!all) return update(the(id));
      const next = () => {
        const a = W().apps.find((x) => x.next && x.updates && x.state === "up" && !x.work);
        if (a) update(a, next);
      };
      next();
    },
    "monitors pause": ({ app: id }) => ((the(id).state = "unwatched"), log("bell", "b", `${the(id).name}: not watched`)),
    "monitors resume": ({ app: id }) => ((the(id).state = "up"), log("bell", "b", `${the(id).name}: watched again`)),
    "monitors mute": ({ app: id, for: k }) => {
      the(id).muted_until = { "1h": now() + 3600, morning: when(8, 0, 25), up: 0, off: 1 }[k];
      log("bell", "b", `${the(id).name}: ${{ "1h": "muted for 1 hour", morning: "muted until tomorrow at 8", up: "muted until it is up", off: "rings again" }[k]}`);
    },
    answer: ({ id, yes }) => {
      drop(id);
      if (!yes) return;
      log("scissors", "c", "report-old removed", true);
      backs.set(W().logs.changes[0].undo, () => W().needs.push(NEED.old()));
    },
    "mcp revoke": ({ grant }) => {
      const m = W().mcp;
      m.grants = m.grants.filter((g) => g.id !== grant);
      m.windows = m.windows.filter((w) => w.grant !== grant);
      // what it asked is nobody's question any more
      if (grant !== "checks") return;
      drop("photos");
      if (W().approval?.state === "waits") W().approval.state = "ended";
      else W().approval ??= { ...APPROVAL(), state: "ended" };
    },
    "window end": ({ grant, kind }) => (W().mcp.windows = W().mcp.windows.filter((w) => !(w.grant === grant && w.kind === kind))),
    "window more": ({ grant }) => (windowOf(grant, "write").until += 3600),
    "window root": ({ grant, hours }) => {
      const g = W().mcp.grants.find((x) => x.id === grant);
      W().mcp.windows.push({ grant, kind: "root", name: g.name, from: now(), until: now() + hours * 3600, changes: 0 });
    },
    backup: () => {
      const b = W().backups, steps = [["Databases", "4 dumped, 210 MB"], ["Files", "212 files, 1.2 GB, 8 changed"], ["To Cloudflare", "84 MB"], ["Check it", "a part read back"]].map(([name, note]) => ({ name, note }));
      b.failed = null;
      const go = (t) => {
        if (W().backups !== b) return;
        const done = Math.floor(t / 1700);
        if (done >= 4) {
          b.running = null;
          b.last = now();
          b.away = true;
          Object.assign(b.checks[0], { state: "up", why: null, last: now() });
          W().apps.forEach((a) => a.backed_up && (a.backed_up = now()));
          b.runs.unshift({ at: now(), size: 1.2e9, by: "you" });
          b.runs = b.runs.slice(0, 4);
          log("safe", "a", "Backup made");
          return sends();
        }
        b.running = { steps, done, share: t / 6800, left: Math.max(1, Math.round((6800 - t) / 170)), bytes: [Math.round(84e6 * clamp((t - 3400) / 1700)), 84e6] };
        sends();
        after(140, () => go(t + 140));
      };
      b.running = { steps, done: 0, share: 0, left: 40, bytes: [0, 84e6] };
      after(700, () => go(0));
    },
    "secret show": ({ id }) => {
      log("envelope", "h", `${W().secrets.list.find((s) => s.id === id).name}'s secret shown`);
      return { value: "FAKE-example-value" };
    },
    "secret set": ({ id, value }) => {
      if (/^(no|wrong)/i.test(value)) return fail("It was refused: the old one stays.");
      const s = W().secrets.list.find((x) => x.id === id);
      Object.assign(s, { state: "works", since: null });
      drop(`secret-${id}`);
      log("envelope", "h", `${s.name}'s secret replaced`);
    },
    undo: ({ code }) => {
      const c = W().logs.changes.find((x) => x.undo === code);
      c.undoing = true;
      after(850, () => {
        Object.assign(c, { undoing: false, undone: now() });
        backs.get(c.undo)?.();
        backs.delete(c.undo);
        W().lately = W().lately.filter((l) => l.what !== c.what && l.what !== c.what.replace(":", ""));
        W().lately.unshift({ icon: c.icon, inks: c.inks, what: `${c.what}: undone`, at: now(), note: "by you" });
        sends();
      });
    },
    "log earlier": () => {
      const L = W().logs;
      L.changes.push(...[["tag", "c", `notes.${DOMAIN} added`, when(16, 2, 21), "you, at the terminal", "31bb"], ["door", "g", "Port 8096 opened at home", when(15, 40, 21), "you, at the terminal", "99ae"]].map(([icon, inks, what, at, who, undo]) => ({ id: undo, icon, inks, what, at, who, undo })));
      L.more = false;
    },
    "devbox wake": () => {
      W().devbox.state = "waking";
      after(1800, () => (Object.assign(W().devbox, { state: "awake", since: null }), sends()));
    },
    "devbox sleep": () => Object.assign(W().devbox, { state: "asleep", since: now() }),
    "devbox update": () => {
      W().devbox.updating = true;
      after(2200, () => (Object.assign(W().devbox, { updating: false, updated: true, version: "1.16.0", next: null }), sends()));
    },
    deny: ({ reason }) => {
      Object.assign(W().approval, { state: "denied", reason, answered: now() });
      drop("photos");
    },
    approve: ({ hours }) => {
      const a = W().approval;
      Object.assign(a, { state: "applying", moved: null, answered: now(), changes: a.changes.filter((c) => !c.dropped) });
      drop("photos");
      const called = (note) => W().mcp.calls.unshift({ id: `c-${now()}`, icon: "tag", inks: "a", command: a.command, at: now(), who: a.who, note });
      const step = (i) => {
        if (W().approval !== a) return;
        if (a.root) {
          Object.assign(a, { state: "done", took: 1.8 });
          called("root");
          return sends();
        }
        if (W().failsAt === i) {
          Object.assign(a, { state: "failed", why_failed: `${a.changes[i].id === "kuma" ? "Uptime Kuma" : "Cloudflare"} did not answer, so the last change was not made.` });
          a.changes[i].failed = true;
          called("stopped half way");
          return sends();
        }
        const c = a.changes[i];
        c.made = true;
        log(c.icon, "a", `${c.what}: ${c.note}`, c.undo, "You said yes to it.", `${a.who}, you said yes`);
        if (i === a.changes.length - 1) {
          Object.assign(a, { state: "done", took: 1.8 });
          called("you said yes");
          if (a.command === "route remove photos") Object.assign(the("photos"), { address: "photos.home", who: "home", home: null });
        }
        sends();
        if (i < a.changes.length - 1) after(850, () => step(i + 1));
      };
      after(700, () => step(0));
      if (hours) W().mcp.windows = [...W().mcp.windows.filter((w) => w.grant !== "checks" || w.kind !== "write"), { grant: "checks", kind: "write", name: "Claude, checks", from: now(), until: now() + hours * 3600, changes: 0, why: "when you approved the removal of photos" }];
    },
    "context share": () => {
      const link = (W().settings.link ||= { id: "l1", address: `https://server.${DOMAIN}/context/q7Rk2vXw9TfLm4ZpB8sHcA` });
      Object.assign(link, { address: `${link.address.split("?")[0]}?v=${Math.floor(now())}`, made: now(), until: now() + 3600, read: 0 });
      return { id: link.id, link: link.address };
    },
    "context share revoke": () => (W().settings.link.until = now()),
    "context share new-address": () => (W().settings.link = { id: "l2", address: `https://server.${DOMAIN}/context/Yb3nWd8KxT5gVu1RzQ6mEj`, made: null, until: null, read: 0 }),
    "app devices test": ({ device }) => {
      W().settings.ringing.find((d) => d.id === device).last = now();
      if (W().settings.ringing.find((d) => d.id === device).here) after(500, () => W().pushes?.({ icon: "phone", inks: "a", title: "moi", words: "Test push. It works.", at: "now" }));
    },
    "push down": ({ on }) => (W().settings.rings_down = on),
    "passkey remove": ({ id }) => (W().settings.passkeys = W().settings.passkeys.filter((k) => k.id !== id)),
    "device out": ({ id }) => (W().settings.devices = W().settings.devices.filter((d) => d.id !== id)),
    "token make": ({ name }) => {
      W().settings.tokens.unshift({ id: `t${now()}`, name, starts: "moi_FAKE", last: null });
      return { token: "moi_FAKEvTn6Yw3bLx9RdE5mHs7J", address: `https://moi.${DOMAIN}` };
    },
    "token stop": ({ id }) => (W().settings.tokens = W().settings.tokens.filter((t) => t.id !== id)),
  };
  return async (what, about) => {
    const verb = verbs[what];
    if (!verb) return fail(`the demo does not know ${what}`);
    const r = await verb(about);
    sends();
    return r && typeof r === "object" && (r.value || r.link || r.token) ? r : {};
  };
};
