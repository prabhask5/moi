/* The journeys of the demo: somebody uses moi, from a beginning to an end. Together they show everything that
   moi can show, and `tests/pages/shown.spec.ts` holds them to that. ARCHITECTURE.md § The app (The demo).
   A journey: `set` makes its server, `at` is the page it begins on, `moments` are done one after another. A
   moment begins a `part` or goes on with it; it `says` what happens in one short sentence, and `does` it with a
   hand that presses what is on the page (hand.js) and with the server's side of things (demo.js). `hold` is how
   long it is looked at. What only a phone has is `phone`, and what only a computer has `wide`; where it
   happens under the bar on a phone, the bar steps `aside`. */
import { APPROVAL, AS_ROOT, START, needing } from "./world.js";

const TOKENS = "https://dash.cloudflare.com/profile/api-tokens";
const the = (W, id) => W.apps.find((a) => a.id === id);
const drop = (W, id) => (W.needs = W.needs.filter((n) => n.id !== id));
const well = (W) => {
  W.needs = [];
  Object.assign(the(W, "media"), { state: "up", since: null, day: Array(24).fill(1), up24: 1 });
  W.metrics.checks.forEach((c) => c.name === "Services" && (c.up = 1));
};
const falls = (W, id, why, since = START) => {
  Object.assign(the(W, id), { state: "down", since, why, up24: 0.998, day: [...the(W, id).day.slice(0, 23), 0] });
  W.needs.unshift({ id: `down-${id}`, kind: "down", app: id, title: the(W, id).name, since, why });
};
const refused = (W, id = "github", more = {}) => Object.assign(W.secrets.list.find((s) => s.id === id), { state: "refused", since: START - 3 * 86400, ...more });
const asks = (more = {}) => (W) => {
  W.approval = Object.assign(APPROVAL(), more);
  drop(W, "photos");
  W.needs.unshift({ ...needing("photos"), ...(more.title ? { title: more.title } : {}) });
};
const quiet = (W) => {
  well(W);
  W.mcp.windows = [];
};
const booting = (W) => {
  W.boot = { at: START - 120, quiet_until: START + 480 };
  W.up_since = START - 120;
  W.needs = [];
  W.apps.forEach((a) => (a.state = a.id === "radio" ? "stopped" : "starting"));
};
const FAILED = () => ({ title: "Not off this server", says: "Last night's copy stayed at home.", done: 2, steps: [["Databases", "4 dumped, 210 MB"], ["Files", "212 files, 1.2 GB"], ["To Cloudflare", "no answer for 10 min, at 03:41"], ["Check it", "not reached"]].map(([name, note]) => ({ name, note })) });
/** Last night's copy stayed at home, on every page that tells of it. */
const stayed = (W) => {
  const b = W.backups, night = START - 22260;
  Object.assign(b, { failed: FAILED(), last: night, away: false, runs: b.runs.filter((r) => r.at <= night).map((r) => (r.at === night ? { ...r, ok: false, took: 660 } : r)) });
  Object.assign(b.checks[0], { state: "down", why: "last night's copy did not leave this server", last: night, up: 0.97 });
  W.lately = W.lately.filter((l) => l.what !== "Backup made");
};
const MANY = ["Albums", "Bakery", "Chess", "Diary", "Events", "Films", "Garden", "House", "Ideas", "Jobs", "Kitchen", "Letters", "Maps", "News"];
const LONG = [["d188b13e703dfc5932d61bf1c4e7a2.eu-1.service.devices.example.org", 1210], ["logs.eu-central-1.metrics.television.example.com", 744], ["app-measurement.example.net", 391], ["v10.events.data.example.co.uk", 204], ["ads.example.com", 77]];
const CODE = "402711", OTHER = "4829135";
/** Press what asks, then the passcode in the window that comes. */
const yes = async (h, what) => {
  await h.press(what);
  await h.rest(700);
  await h.keys(CODE);
};
/** Back to what it came from: on a computer the places at the left lead there. */
const back = (h) => h.press(h.isWide() && !document.querySelector(".view:last-of-type .back") ? "#rail .on" : ".back");

export const JOURNEYS = [
  {
    name: "Getting in", about: "The link from the server, a passcode and a passkey.", at: "/setup/demo", out: true,
    set: (W) => {
      quiet(W);
      W.setup = { step: 1 };
    },
    moments: [
      { part: "The link", says: "The server printed a link, and this is its page.", phone: true, hold: 2600 },
      { part: "A passcode", says: "Now a passcode. Six digits, or more.", does: async (h) => (h.installed(), await h.open("/setup/demo", (W) => (W.setup = { step: 2 })), await h.there("[data-pad]"), await h.rest(500), await h.tap("Longer"), await h.rest(300), await h.keys(OTHER)) },
      { says: "Once more, and a slip of the finger.", does: (h) => h.keys("4829136") },
      { says: "So it starts again.", does: async (h) => (await h.keys(CODE), await h.rest(900), await h.keys(CODE)) },
      { part: "A passkey", says: "A passkey opens moi with your face.", does: async (h) => (await h.there(".offer"), await h.rest(900), await h.tap("Add a passkey")) },
      { part: "It rings", says: "moi tries whether this device can ring.", does: async (h) => (h.change((W) => (W.deaf = "Notifications are off for moi. In Settings, Notifications, moi, turn them on, then try again.")), await h.tap("Allow pushes")) },
      { says: "They were off. Now they are on.", does: async (h) => (h.change((W) => (W.deaf = null)), await h.tap("Allow pushes"), await h.says("It rang")), hold: 2600 },
      { says: "And moi opens.", does: (h) => h.tap("Open moi") },
      { says: "A computer may as well stay quiet.", wide: true, does: async (h) => (await h.open("/setup/demo", (W) => (W.setup = { step: 3 })), await h.rest(900), await h.press('[data-do="setup:later"]'), await h.rest(1700), await h.tap("Open moi")) },
      { part: "The next time", says: "Another day this device asks for the passcode.", does: async (h) => (await h.signsOut(), await h.there("[data-pad]"), await h.rest(900), await h.keys("111111")) },
      { says: "After five wrong ones everybody waits.", does: async (h) => { for (let i = 0; i < 4; i++) (await h.keys("111111"), await h.rest(700)); }, hold: 3200 },
      { says: "A passkey goes on working meanwhile.", does: async (h) => (h.change((W) => (W.late = true)), await h.tap("Use a passkey"), await h.rest(2600), await h.tap("Use a passkey")) },
      { part: "The passcode opens it", says: "Each digit gives the lock other colours.", does: async (h) => (await h.signsOut((W) => (W.until = W.wrong = 0)), await h.there("[data-pad]"), await h.rest(700), await h.keys(CODE)) },
      { part: "Before there was one", says: "Whoever has only a passkey comes in with it.", does: async (h) => (await h.signsOut((W) => (W.settings.passcode = null)), await h.rest(1200), await h.tap("Use a passkey")) },
      { says: "moi asks once for a passcode beside it.", does: async (h) => (await h.there("[data-pad]"), await h.rest(1200), await h.tap("Not now")) },
      { says: "You can still choose one, in Settings.", does: async (h) => (await h.rest(700), await h.press('[data-go="/settings/passcode/new"]'), await h.rest(500), await h.keys(CODE), await h.rest(900), await h.keys(CODE), await h.rest(1200)) },
      { says: "With neither, the server makes a link.", does: (h) => h.signsOut((W) => Object.assign(W.settings, { passkeys: [], passcode: null })), hold: 2600 },
      { part: "The link again", says: "A link works once, and for ten minutes.", does: (h) => h.open("/setup/demo", (W) => (W.setup = { gone: true })), hold: 2600 },
    ],
  },
  {
    name: "A quiet day", about: "Every app, the server, and what it has been doing.", opens: true, set: quiet,
    moments: [
      { part: "moi opens", says: "moi is switched on.", does: (h) => h.film() },
      { says: "Nothing needs you today.", does: async (h) => (await h.rest(900), await h.scroll(), await h.rest(500), await h.scroll(0, 900), await h.press(".art canvas", { nth: 1 })) },
      { says: "A finger on a graph reads it.", does: (h) => h.along(".graph .plot"), hold: 900 },
      { says: "In Safari it says that it can be an app.", phone: true, does: async (h) => (h.safari(), await h.rest(2200), await h.press(".say .no")), hold: 600 },
      { part: "The apps", says: "Every app, and its last 24 hours.", does: async (h) => (await h.tap("Apps"), await h.rest(1200), await h.scroll()) },
      { says: "A touch gives a picture other colours.", does: async (h) => (await h.scroll(0, 900), await h.press(".art canvas"), await h.rest(500), await h.press(".art canvas", { nth: 3 })), hold: 1200 },
      { says: "One of them, with its numbers.", does: async (h) => (await h.press('[data-go="/apps/notes"]'), await h.rest(1500), await h.scroll()) },
      { says: "One that another tool looks after.", does: async (h) => (h.change((W) => Object.assign(the(W, "radio"), { by: "a deploying tool", updates: false, backed_up: null, fungible: true })), await back(h), await h.press('[data-go="/apps/radio"]'), await h.rest(700), await h.scroll()) },
      { says: "One runs on the server itself, one in devbox.", does: async (h) => (h.change((W) => ["recipes", "code"].forEach((id) => Object.assign(the(W, id), { containers: 0, memory: null, cpu: null, no: ["amem", "acpu"], next: null }))), h.change((W) => (W.devbox.names.unshift("code.example.com"), Object.assign(W.devbox, { state: "awake", since: null }))), await back(h), await h.rest(500), await h.scroll(), await h.rest(900), await h.press('[data-go="/server/devbox"]'), await h.rest(900)) },
      { part: "The server", says: "Everything moi looks after.", does: (h) => h.tap("Server") },
      { says: "Its numbers, live while you look.", does: async (h) => (await h.tap("Metrics"), await h.rest(1800)) },
      { says: "The last week, the month, the hour.", does: async (h) => { for (const r of ["7 d", "30 d", "1 h", "24 h"]) (await h.tap(r), await h.rest(1000)); } },
      { says: "Now it has much to do.", does: async (h) => (h.jump({ mem: 1, cpu: 1, heat: 1, disk: 1 }), await h.rest(3400), await h.scroll()) },
      { part: "The house", says: "What AdGuard kept out of the house.", does: async (h) => (await back(h), await h.tap("AdGuard"), await h.rest(1400), await h.scroll()) },
      { says: "Long addresses stand whole.", does: (h) => h.change((W) => (W.adguard.most = LONG)) },
      { part: "What was done", says: "Every change, and why.", does: async (h) => (await back(h), await h.tap("Logs"), await h.rest(1200), await h.press("button.tell", { nth: 1 }), await h.rest(1500), await h.press("button.tell", { nth: 2 })) },
      { says: "Older ones, too.", does: async (h) => (await h.scroll(), await h.tap("Earlier ones"), await h.rest(500), await h.scroll()) },
      { says: "And what moi does by itself.", does: async (h) => (await h.scroll(0, 700), await h.tap("Jobs")) },
      { part: "A link for a chat", says: "A link that tells a chat what this server is.", does: async (h) => (await h.press('[data-go="/"]'), await h.rest(600), await h.press('[data-do="link"]'), await h.there(".say .do")), hold: 300 },
      { says: "And taken back.", does: (h) => h.press(".say .do") },
    ],
  },
  {
    name: "Something is down", about: "It rings, you look, and moi brings it back.",
    set: (W) => {
      quiet(W);
      falls(W, "media", "Connection refused.", START - 180);
      Object.assign(the(W, "media"), { down_note: "Its container stopped by itself at 09:38.", day: [...Array(23).fill(1), 0] });
    },
    moments: [
      { part: "It rings", says: "It rings, wherever you are.", does: async (h) => (h.lock(5), await h.rest(2600)) },
      { says: "The push leads to the app.", does: (h) => h.press('.push[data-to="/apps/media"]') },
      { part: "Bring it back", says: "Restarting asks first.", does: async (h) => (await h.press('[data-do="restart"]'), await h.rest(1500), h.isWide() ? await h.tap("Stay") : (await h.pull(".sheet .grip", 40), await h.rest(500), await h.pull(".sheet .grip"))) },
      { says: "Then it goes away, and comes back.", does: async (h) => (await h.press('[data-do="restart"]'), await h.rest(700), await h.press('[data-do="restart!"]'), await h.rest(3800)) },
      { part: "Another one", says: "Notes goes down while you look.", does: async (h) => (await back(h), await h.rest(1200), h.change((W) => (falls(W, "notes", "It answers 502."), (the(W, "notes").day[23] = 0)))) },
      { says: "It need not ring for an hour.", does: async (h) => (await h.press('[data-do="mute"]'), await h.rest(1300), await h.tap("1 hour"), await h.rest(1700)) },
      { says: "Home says so, too.", does: async (h) => (await h.press('[data-go="/"]'), await h.rest(1500), await h.press('[data-go="/apps"]')) },
      { says: "Or until it is up again.", does: async (h) => (await h.press('[data-do="ring"]'), await h.rest(900), await h.press('[data-do="mute"]'), await h.rest(700), await h.tap("1 hour"), await h.rest(900), await h.tap("Undo"), await h.rest(900), await h.press('[data-do="mute"]'), await h.rest(900), await h.tap("Until it is up"), await h.press('[data-go="/"]'), await h.rest(1500), await h.press('[data-go="/apps"]'), await h.rest(500), h.change((W) => (Object.assign(the(W, "notes"), { state: "up", since: null }), drop(W, "down-notes")))) },
      { part: "Stop and start", says: "One that you stop stays off.", does: async (h) => (await h.press('[data-go="/apps/radio"]'), await h.rest(700), await h.press('[data-do="stop"]'), await h.rest(1300), await h.press('[data-do="stop!"]')) },
      { says: "Until you start it.", does: async (h) => (await back(h), await h.rest(900), await h.press('[data-do="start"]'), await h.rest(3600)) },
      { says: "Nobody has to watch every app.", does: async (h) => (await h.press('[data-go="/apps/radio"]'), await h.press('[data-do="unwatch"]'), await h.rest(1200), await back(h), await h.rest(1500), await h.press('[data-go="/apps/radio"]'), await h.rest(500), await h.press('[data-do="watch"]'), await h.rest(900), await h.press('[data-do="unwatch"]'), await h.rest(900), await h.tap("Undo")) },
      { part: "New versions", says: "A new version. Its data is copied first.", does: async (h) => (await back(h), await h.press('[data-go="/apps/photos"]'), await h.rest(1100), await h.press('[data-do="update"]'), await h.rest(5400), await h.scroll(), await back(h)) },
      { says: "Only one change at a time.", does: async (h) => (h.change((W) => ((W.refuses = "Another change is running: a backup, for 40 s more."), (the(W, "code").next = "5.0"))), await h.scroll(0, 500), await h.press('[data-do="update"]')) },
      { says: "Try again, and then all that are left.", does: async (h) => (h.change((W) => (W.refuses = null)), await h.tap("Try again"), await h.rest(5200), await h.tap("Update all"), await h.rest(9000)) },
    ],
  },
  {
    name: "A session asks", about: "What Claude wants to do, and your yes or no.",
    set: (W) => {
      quiet(W);
      W.slow = 1100;
    },
    moments: [
      { part: "It asks", says: "Claude would like to remove a name.", does: async (h) => (await h.rest(900), h.change(asks()), h.push(1), await h.rest(1500)) },
      { says: "What it would change, line by line.", does: async (h) => (await h.press('[data-go="/approve/photos"]'), await h.rest(2200), await h.scroll()) },
      { part: "No", says: "No, and why.", does: async (h) => (h.isWide() || (await h.tap("Deny")), await h.write("textarea", "Keep photos, I still share albums from it."), await h.press('[data-do="deny"]')), hold: 3200 },
      { part: "Yes", says: "The next question, on another day.", does: (h) => h.open("/approve/photos", asks({ answers: [{ question: "The public name photos.example.com: Take it away?", answer: "yes", given: true }, { question: "Its monitor in Uptime Kuma: Delete it with its history?", answer: "yes", given: true }] })) },
      { says: "This time it may, and write on for 4 hours.", does: async (h) => (await h.tap("4 h"), await h.rest(500), await yes(h, '[data-do="approve"]'), await h.rest(3600)), hold: 3000 },
      { part: "The server moved on", says: "Something changed while you read.", does: (h) => h.open("/approve/photos", (W) => (asks()(W), (W.mcp.windows = []))) },
      { says: "So here is the new plan.", does: (h) => h.change((W) => (Object.assign(W.approval, { moved: "Someone paused the Photos monitor at 09:40. It's one change fewer." }), (W.approval.changes[2] = { ...W.approval.changes[2], dropped: true, note: "already paused" }))) },
      { says: "It stops half way, and says so.", does: async (h) => (h.change((W) => (W.failsAt = 1)), await yes(h, '[data-do="approve"]'), await h.rest(2600)), hold: 2600 },
      { part: "A secret", says: "Claude needs a secret, and never sees it.", does: async (h) => (await h.open("/approve/photos", (W) => (asks({ asks: "Run moi init domain?", title: "Run moi init domain", command: "init domain", window: false, why: "it needs a secret from you", did: "example.com leads here", changes: [{ id: "tunnel", icon: "tunnel", what: "Tunnel", note: "none → moi, at Cloudflare", undo: "3ac8" }, { id: "dns", icon: "sign", what: "DNS record", note: "*.example.com → the tunnel", undo: "e507" }], undoable: true, where: "at Cloudflare and here", secrets: [{ name: "cloudflare", title: "A new Cloudflare token", label: "Cloudflare API token", permissions: "Zone read, DNS edit, Tunnel edit", link: TOKENS }] })(W), (W.failsAt = null))), await h.rest(1500), await h.write("input[type=password]", "FAKE-token-of-mine")) },
      { says: "You type it here.", does: async (h) => (await yes(h, '[data-do="approve"]'), await h.rest(3400)) },
      { part: "As root", says: "A command stands whole, as it will run.", does: async (h) => (await h.open("/approve/photos", (W) => (W.approval = AS_ROOT())), await h.rest(1200), await h.scroll(), await h.press('[data-do="approve"]'), await h.rest(1700), await h.tap("Not yet")) },
      { part: "Too late", says: "Answered on another device.", does: async (h) => (await h.open("/approve/photos", asks()), await h.rest(1200), h.change((W) => Object.assign(W.approval, { state: "denied", answered: START, reason: "" }))) },
      { says: "After an hour it runs out.", does: (h) => h.open("/approve/photos", (W) => (asks({ state: "expired", at: START - 3660, until: START - 60 })(W), drop(W, "photos"))), hold: 2600 },
      { says: "The session itself has ended.", does: (h) => h.open("/approve/photos", (W) => (asks({ state: "ended" })(W), drop(W, "photos"))) },
      { says: "An old link leads nowhere.", does: (h) => h.open("/approve/older") },
    ],
  },
  {
    name: "The terminal", about: "The server's own shell, wherever you are.",
    set: (W) => {
      quiet(W);
      W.asks = true;
    },
    moments: [
      { part: "Opening it", says: "Terminal asks who you are.", does: async (h) => (await h.press('[data-go="/terminal"]'), await h.rest(1100)) },
      { says: "Not now is an answer, too.", does: async (h) => (await h.tap("Not now"), await h.rest(1200)) },
      { says: "The shell may not open, and says why.", does: async (h) => (h.change((W) => (W.shut = "Tmux, which keeps the session, did not start.")), await h.press('[data-go="/terminal"]'), await h.rest(600), await h.keys(CODE), await h.rest(1500)) },
      { says: "Then it comes into focus.", does: async (h) => (h.change((W) => (W.shut = null)), await h.press('[data-do="terminal:again"]'), await h.there(".xterm"), await h.rest(1500)) },
      { part: "A command", says: "It is the server's own shell.", does: async (h) => (h.types("moi status\r"), await h.rest(3000)) },
      { says: "And another one.", does: async (h) => (h.types("ls\r"), await h.rest(1600)) },
      { says: "The keys that a phone doesn't have.", phone: true, does: async (h) => { for (const k of ["Up", "ctrl"]) (await h.press(`.keys [aria-label="${k}"], .keys button:nth-child(${k === "ctrl" ? 3 : 4})`), await h.rest(500)); h.types("c"); await h.rest(900); } },
      { part: "The connection", says: "The connection is lost. What runs goes on.", aside: true, does: async (h) => (h.cut(), await h.rest(3400)) },
      { says: "Sometimes the shell itself doesn't open.", aside: true, does: async (h) => (h.cut("Tmux, which keeps the session, did not answer."), await h.rest(3600)) },
      { part: "The end", says: "exit ends it, and a new one opens.", aside: true, does: async (h) => (h.types("exit\r"), await h.rest(2600)) },
      { part: "Later", says: "A quarter of an hour away, and it asks again.", does: async (h) => (await h.press('[data-go="/"]'), h.passes(16), await h.press('[data-go="/terminal"]'), await h.rest(900), await h.keys(CODE), await h.rest(1400)) },
    ],
  },
  {
    name: "Looking after it", about: "Backups, checks and what nobody needs.",
    set: (W) => {
      quiet(W);
      W.needs = [needing("old"), needing("github")];
      refused(W);
      W.secrets.list[0].replace.why = "devbox uses it to open pull requests. The one you have was refused on Monday.";
    },
    moments: [
      { part: "What nobody needs", says: "An old job. moi asks before it removes it.", does: async (h) => (await h.rest(900), await h.press('[data-do="answer:yes"]'), await h.rest(1500), await h.tap("Stay")) },
      { says: "With your passcode it is gone.", does: async (h) => (await yes(h, '[data-do="answer:yes"]'), await h.rest(900)) },
      { part: "A secret", says: "GitHub refuses its secret.", does: async (h) => (await h.press('.need [data-go="/server/secrets"]'), await h.rest(1500), await h.press('[data-go="/server/secrets/github"]')) },
      { says: "An empty field says so.", does: async (h) => (await h.press('[data-do="save"]'), await h.rest(1200)) },
      { says: "A wrong one is not taken.", does: async (h) => (await h.write("input[type=password]", "wrong"), await yes(h, '[data-do="save"]'), await h.rest(900)) },
      { says: "A good one is kept.", does: async (h) => (await h.write("input[type=password]", "FAKE-new-token"), await yes(h, '[data-do="save"]'), await h.rest(3400)) },
      { says: "Shown for half a minute.", does: async (h) => (await yes(h, '[data-do="show"][data-on="adguard"]'), await h.rest(2600), await h.tap("Copy"), await h.rest(1100), await h.tap("Hide")) },
      { says: "One was never set.", does: async (h) => (h.change((W) => refused(W, "email", { never: true, since: null })), await h.scroll()) },
      { part: "Backups", says: "Everything that matters, every night.", does: async (h) => (await back(h), await h.tap("Backups"), await h.rest(1200), await h.scroll(), await h.scroll(0, 700)) },
      { says: "Or now.", does: async (h) => (await h.tap("Back up now"), await h.rest(8200)) },
      { says: "One night it didn't leave the house.", does: (h) => h.change(stayed), hold: 2600 },
      { says: "Try it again.", does: async (h) => (await h.tap("Try again"), await h.rest(2400)) },
      { part: "devbox", says: "The devbox sleeps until you need it.", does: async (h) => (await back(h), await h.press('[data-go="/server/devbox"]'), await h.rest(900), await h.tap("Wake it"), await h.rest(2600)) },
      { says: "A new release of it.", does: async (h) => (await h.press('[data-do="devbox:update"]'), await h.rest(3400)) },
      { says: "Back to sleep.", does: (h) => h.tap("Put it to sleep") },
      { says: "Sometimes it doesn't answer.", does: (h) => h.change((W) => (Object.assign(W.devbox, { state: "down", why: "Its machine runs, but nothing in it answers." }), Object.assign(W.devbox.checks[0], { state: "down", why: "no answer for a minute", up: 0.998 }))) },
      { part: "A check fails", says: "A disk is nearly full.", does: async (h) => (h.change((W) => Object.assign(W.metrics.checks[1], { state: "down", why: "the media disk is 93 % full", up: 0.94 })), h.change((W) => (W.metrics.disks[1].used = 3.72e12)), await back(h), await h.rest(1400), await h.tap("Metrics"), await h.rest(700), await h.show('[data-k="check-Storage"]')) },
      { part: "Undo", says: "What was done can be taken back.", does: async (h) => (await back(h), await h.press('[data-go="/server/logs"]'), await h.rest(900), await h.press('[data-do="undo"]'), await h.rest(700), await h.confirm(), await h.rest(1600)) },
    ],
  },
  {
    name: "Claude and ChatGPT", about: "Who may use moi, for how long, and what they did.", at: "/oauth/authorize", out: true, set: well,
    moments: [
      { part: "Let one in", says: "A chat asks to use moi.", does: async (h) => { for (const i of [0, 1, 3, 2]) (await h.press(`[data-do="grant:level"][data-on="${i}"]`), await h.rest(500)); }, hold: 900 },
      { says: "For a week, with your passcode.", does: async (h) => (await h.scroll(), await h.tap("7 d"), await yes(h, '[data-do="grant:yes"]'), await h.rest(900)) },
      { part: "The sessions", says: "One picture for each.", does: async (h) => (await h.rest(900), await h.scroll(), await h.scroll(0, 700)) },
      { says: "The address that a chat asks for.", does: async (h) => (await h.press('[data-do="copy:address"]'), await h.rest(900), await h.scroll(0, 700)) },
      { says: "What they did, newest first.", does: async (h) => (await h.tap("Activity"), await h.rest(1300), await h.scroll(), await h.scroll(0, 700), await h.tap("Sessions")) },
      { part: "Without asking", says: "This one may write without asking.", does: async (h) => (await h.press('[data-go="/mcp-sessions/laptop/writes"]'), await h.rest(1700)) },
      { says: "An hour more.", does: async (h) => (await h.press('[data-do="more"]'), await h.rest(700), await h.confirm()) },
      { says: "Or no longer.", does: async (h) => (await h.press('[data-do="end:writes"]'), await h.rest(1500)) },
      { part: "Root", says: "Root is off until you turn it on.", does: async (h) => (await h.show(".root"), await h.tap("4 hours"), await yes(h, '[data-do="root"]')) },
      { says: "Every command, as it runs.", does: async (h) => (await h.commands(), await back(h), await h.rest(700), await h.press('[data-go$="/root"]')) },
      { says: "And off again.", does: async (h) => (await h.press('[data-do="end:root"]'), await h.rest(1500)) },
      { says: "That window is no more.", does: async (h) => (await h.open("/mcp-sessions/laptop/root"), await h.rest(900), await h.open("/mcp-sessions/laptop/writes"), await h.rest(900), await h.tap("To MCP")) },
      { part: "The last one goes", says: "A session ends, the others close up.", does: async (h) => { for (const id of ["added", "checks", "phone"]) (await h.press(`[data-do="end:grant"][data-on="${id}"]`), await h.confirm(), await h.rest(1100)); } },
      { says: "Nobody can use moi.", does: async (h) => (await h.press('[data-do="end:grant"]'), await h.confirm()) },
      { says: "Another one comes.", does: (h) => h.change((W) => W.mcp.grants.push({ id: "new", name: "Claude, tablet", level: "plan", until: START + 30 * 86400 })) },
    ],
  },
  {
    name: "Settings", about: "This device, the others, and who has a key.", set: quiet,
    moments: [
      { part: "This device", says: "Settings, each with its own page.", does: (h) => h.press('[data-go="/settings"]') },
      { says: "Night, or day.", does: async (h) => (await h.press('[data-do="night"]'), await h.rest(1600), await h.press('[data-do="night"]')) },
      { says: "Lock it, so that moi asks when you come back.", does: async (h) => (await yes(h, '[data-do="lock"]'), await h.rest(900)) },
      { says: "You were away.", does: async (h) => (await h.locks(), await h.rest(1100), await h.keys("111111"), await h.rest(900), await h.keys(CODE), await h.rest(700)) },
      { says: "With no signal it opens, too.", does: async (h) => (h.lose({ off: true }), await h.locks(), await h.rest(900), await h.keys("111111"), await h.rest(900), await h.keys(CODE), await h.rest(900), h.find(), await h.rest(1500)) },
      { part: "Passcode", says: "How soon it asks, and your passkeys.", does: async (h) => (await h.press('[data-go="/settings/passcode"]'), await h.rest(1100), await h.choose('[data-pick="soon"]', "0"), await h.rest(700), await back(h), await h.rest(1100), await h.press('[data-go="/settings/passcode"]'), await h.scroll()) },
      { says: "Another passkey.", does: async (h) => (await yes(h, '[data-do="passkey:add"]'), await h.rest(1700), await h.press('[data-do="passkey:remove"]', { nth: 1 }), await h.rest(500), await h.keys(CODE)) },
      { says: "Another passcode.", does: async (h) => (await h.press('[data-go="/settings/passcode/new"]'), await h.rest(500), await h.keys(CODE), await h.rest(900), await h.keys("271828"), await h.rest(900), await h.keys("271828"), await h.rest(1200)) },
      { part: "Devices", says: "Somebody signed in. Every device hears of it.", does: async (h) => (await back(h), await h.rest(700), h.change((W, now) => W.settings.devices.splice(1, 0, { id: "d5", name: "Chrome on Windows", last: now })), h.lock(4), await h.rest(3000), await h.press(".push")), hold: 2200 },
      { says: "That was not you. Signing it out asks first.", does: async (h) => (await h.press('[data-do="device:out"]'), await h.rest(1100), await h.press('[data-do="device:out!"]')) },
      { says: "One that signs in elsewhere glows.", does: (h) => h.change((W) => W.settings.devices.push({ id: "d4", name: "moi on iPad", last: null })) },
      { part: "API tokens", says: "One token for an iPhone app.", does: async (h) => (await back(h), await h.press('[data-go="/settings/tokens"]'), await h.rest(700), await h.write("#new-token", "The iPhone app"), await yes(h, '[data-do="token:make"]'), await h.rest(1500), await h.press('[data-do="copy"][data-on="token"]')) },
      { says: "Stopped, it opens nothing any more.", does: async (h) => (await h.press('[data-do="token:stop"]', { nth: 1 }), await h.rest(1100), await h.press('[data-do="token:stop!"]')) },
      { part: "What rings", says: "A test push for each device.", does: async (h) => (await back(h), await h.press('[data-go="/settings/notifications"]'), await h.rest(700), await h.press('[data-do="push:test"]'), await h.rest(2600), await h.press('[data-do="push:down"]')) },
      { says: "All of them off here, with one switch.", does: async (h) => (await h.rest(500), await h.press('[data-do="push:off"]'), await h.rest(2200)) },
      { says: "On again, if the phone allows it.", does: async (h) => (h.change((W) => ((W.settings.here_rings = false), (W.settings.ringing = [{ id: "pad", name: "iPad", last: null, rings: true }]), (W.deaf = "Notifications are off for moi."))), await h.rest(900), await h.press('[data-do="push:on"]'), await h.rest(2400), h.change((W) => (W.deaf = null)), await h.press('[data-do="push:on"]'), await h.rest(1700)) },
      { part: "The context link", says: "One address, which chats read for an hour.", does: async (h) => (await back(h), await h.press('[data-go="/settings/links"]'), await h.rest(1500), await h.press('[data-do="link:revoke"]'), await h.rest(1300)) },
      { says: "Copied again, it is the same address with a new ending.", does: async (h) => (await h.press('.body [data-do="link"]'), await h.rest(3200)) },
      { says: "Another address, and the old one is over for good.", does: async (h) => (await h.press('[data-do="link:new"]'), await h.rest(1300), await h.press('[data-do="link:new!"]'), await h.rest(1500)) },
      { says: "The version, the API and the source.", does: async (h) => (await back(h), await h.press('[data-go="/settings/about"]')) },
      { part: "Goodbye", says: "Signed out, this device keeps nothing.", does: async (h) => (await back(h), await h.press('[data-go="/settings/devices"]'), await h.press('[data-do="signout:all"]'), await h.rest(1200), await h.tap("Stay"), await h.press('[data-do="signout"]'), await h.rest(900), await h.press('[data-do="signout!"]')) },
    ],
  },
  {
    name: "No signal", about: "What moi shows when it can't be reached.", set: quiet,
    moments: [
      { part: "The signal goes", says: "The signal is gone. You see it as it was.", does: async (h) => (await h.rest(900), h.lose({ off: true })), hold: 5200 },
      { says: "To read, but not to press.", does: async (h) => (await h.tap("Apps"), await h.rest(1500), await h.press('[data-go="/"]')) },
      { says: "And it is back.", does: (h) => h.find(), hold: 3000 },
      { part: "The server is away", says: "There is signal, and no answer.", does: (h) => h.lose(), hold: 3200 },
      { says: "moi goes on trying, or you do.", does: async (h) => (await h.press(".say .do"), await h.rest(900)) },
      { part: "The first time", says: "Opened on a slow line.", does: (h) => h.open("/apps", (W) => (W.far = 4200), { fresh: true }) },
      { says: "Opened with nothing to show yet.", does: (h) => h.open("/apps", (W) => ((W.far = 0), (W.away = true)), { fresh: true }), hold: 3600 },
      { says: "The page comes as soon as moi does.", does: (h) => h.find() },
      { says: "The same without a signal.", does: async (h) => (await h.open("/apps", (W) => (W.off = true), { fresh: true }), await h.rest(2600), h.find()) },
      { part: "moi has stopped", says: "The server runs, and moi doesn't.", does: (h) => h.open("/", (W) => ((W.stopped = true), (W.settings.passkeys = []))), hold: 2400 },
      { says: "Without a passkey, ssh leads in at home.", does: async (h) => (h.asks(), await h.tap("Open in Terminal"), await h.rest(1700), await h.tap("Not now")) },
      { says: "With one, the command is typed already.", does: async (h) => (await h.open("/", (W) => (W.settings.passkeys = [{ id: "k1", name: "iPhone", made: START, used: START }])), h.asks(), await h.tap("Open in Terminal"), await h.rest(700), await h.tap("Use a passkey"), await h.rest(4200)) },
      { part: "After a restart", says: "One app after another comes back.", does: async (h) => (await h.open("/", (W) => ((W.stopped = false), booting(W))), await h.boots()) },
      { says: "One doesn't, and rings once.", does: async (h) => (h.change((W, now) => (Object.assign(W.apps[0], { state: "down", why: null }), Object.assign(W.boot, { at: now - 605, quiet_until: now - 5 }))), await h.rest(1200), h.lock(3), await h.rest(2400), await h.press(".push")) },
      { says: "Then everything is up.", does: (h) => h.change((W, now) => ((W.apps[0].state = "up"), (W.boot.done = now))) },
      { part: "More than one thing", says: "Something new, while you are elsewhere.", does: async (h) => (h.change((W) => ((W.boot = null), quiet(W))), await h.open("/apps"), await h.rest(900), h.change((W) => W.needs.unshift(needing("photos"))), await h.rest(1500), h.change((W) => W.needs.push(needing("old"), needing("github")))) },
      { says: "Show leads to it.", does: (h) => h.press(".say .do") },
      { part: "A new version", says: "It says so, and never reloads by itself.", does: async (h) => (h.newer(), await h.rest(1600), await h.press(".say .no")) },
    ],
  },
  {
    name: "A new server", about: "Before there is anything on it, and when there is much.",
    set: (W) => {
      quiet(W);
      Object.assign(W, { apps: [], lately: [], adguard: null, devbox: null });
      W.mcp.grants = [];
      W.mcp.calls = [];
      Object.assign(W.metrics, { source: "moi", by_memory: [], by_cpu: [] });
      Object.assign(W.backups, { last: null, runs: [] });
      W.backups.checks.forEach((c) => (c.last = null));
      Object.assign(W.logs, { today: 0, changes: [], more: false });
      Object.assign(W.settings, { link: null, tokens: [], devices: W.settings.devices.slice(0, 1) });
      W.settings.passkeys = [{ ...W.settings.passkeys[0], used: null }];
      W.secrets.list = W.secrets.list.slice(0, 1);
    },
    moments: [
      { part: "Nothing yet", says: "No app has a name yet.", does: async (h) => (await h.rest(500), await h.tap("Apps")) },
      { says: "Nobody was let in.", does: async (h) => (await h.tap("MCP"), await h.rest(1200), await h.tap("Activity")) },
      { part: "The server", says: "It has fewer cards.", does: async (h) => (await h.tap("Server"), await h.rest(1300), await h.tap("Metrics"), await h.rest(1600)) },
      { says: "No backup, no change.", does: async (h) => (await back(h), await h.tap("Backups"), await h.rest(1600), await back(h), await h.tap("Logs"), await h.rest(1200)) },
      { part: "Settings", says: "One secret, one device.", does: async (h) => (await back(h), await h.tap("Secrets"), await h.rest(1300), await h.press('[data-go="/settings"]'), await h.rest(900), await h.press('[data-go="/settings/links"]'), await h.rest(900), await back(h), await h.press('[data-go="/settings/passcode"]'), await h.rest(1200), await back(h), await back(h)) },
      { part: "The first backup", says: "It is on this server only.", does: async (h) => (h.change((W) => Object.assign(W.backups, { last: START - 86400, size: 2.1e8, databases: 1, away: false, next: null, runs: [{ at: START - 86400, size: 2.1e8, took: 12 }], checks: W.backups.checks.map((c, i) => (i ? c : { ...c, last: START - 86400 })) })), await h.press('[data-go="/server"]'), await h.press('[data-go="/server/backups"]')) },
      { part: "The first app", says: "The first app gets its name.", does: async (h) => (await h.tap("Apps"), await h.rest(900), h.change((W) => (W.apps = [h.world.app("notes")]))), hold: 2400 },
      { part: "Many", says: "And one day there are twenty.", does: async (h) => (h.change((W) => { W.apps = h.world.apps(); well(W); W.apps.push(...MANY.map((n, i) => ({ ...W.apps[1 + (i % 5)], id: n.toLowerCase(), name: n, order: 6 + i, address: `${n.toLowerCase()}.example.com`, next: null, inks: "acdefhb"[i % 7], state: { 11: "stopped", 12: "unwatched" }[i] || "up" }))); }), await h.rest(1800), await h.scroll()) },
      { says: "Much at once, on Home.", does: async (h) => (h.change((W) => { falls(W, "media", "Connection refused."); falls(W, "code", "It answers 502."); W.needs.push(needing("photos"), needing("old"), needing("github"), { id: "cf", kind: "wrong", icon: "tunnel", inks: "c", title: "The tunnel isn't connected", note: "nobody outside can open your apps", command: "moi check" }, { id: "big", kind: "asks", icon: "ticket", title: "Code 4 → 5 is a big step", note: "its own notes say what changes", yes: "Take it", no: "Not now", asks: "Take the big step" }); }), await h.press('[data-go="/"]'), await h.rest(1500), await h.scroll(), await h.press('[data-go="/apps"]'), await h.rest(1500), await h.press('[data-go="/"]')) },
      { part: "Only the sessions", says: "moi can also be there for Claude alone.", does: async (h) => (await h.open("/mcp-sessions", (W) => { W.pages = "mcp"; W.needs = [needing("photos")]; W.mcp.grants = [{ id: "laptop", name: "Claude, laptop", level: "write", until: START + 6 * 86400 }]; }), await h.rest(1700), await h.press('[data-go="/settings"]')) },
    ],
  },
  {
    name: "When something is wrong", about: "A wrong address, a page that breaks, and what moi can't know.",
    set: (W) => {
      quiet(W);
      W.settings.none_rings = true;
      W.settings.push_why = null;
    },
    moments: [
      { part: "Nobody can be rung", says: "No device gets moi's pushes any more.", does: async (h) => (await h.rest(1500), await h.press('[data-do="push:on"]'), await h.rest(2200)) },
      { part: "A wrong address", says: "There is no such page.", does: async (h) => (await h.open("/nowhere", (W) => (W.settings.none_rings = false)), await h.rest(1500), await h.home()) },
      { says: "Nor such an app, nor such a secret.", does: async (h) => (await h.open("/apps/older"), await h.rest(1500), await h.open("/server/secrets/older"), await h.rest(1500), await h.tap("To Secrets")) },
      { part: "A page that breaks", says: "It takes only itself with it.", does: async (h) => (await h.open("/"), h.breaks(), await h.tap("Apps"), await h.rest(2200)) },
      { says: "Once more, and it is there.", does: async (h) => (h.breaks(false), await h.press('[data-do="broke:again"]')) },
      { part: "What can't be read", says: "Where a number is missing, there is a gap.", does: async (h) => (h.change((W) => { W.gap = true; Object.assign(W.numbers, { heat: null, cpu: null, mem_max: null, cores: null }); }), await h.tap("Server"), await h.rest(700), await h.tap("Metrics"), await h.rest(1800)) },
      { part: "Set up wrong", says: "One sentence, and one command.", does: async (h) => (h.change((W) => Object.assign(W.adguard, { state: "wrong", wrong: { says: "Your router still sends everyone to another DNS server, so nothing is blocked.", title: "One change in your router", note: "This says where, step by step.", command: "moi init adguard" } })), await back(h), await h.rest(1500), await h.tap("AdGuard"), await h.rest(1200)) },
      { says: "Two secrets are refused.", does: async (h) => (h.change((W) => (Object.assign(W.adguard, { state: "works" }), refused(W), refused(W, "cloudflare"))), await back(h)) },
      { says: "Several things at once.", does: async (h) => (h.change((W) => { refused(W); refused(W, "kuma", { never: true, since: null }); stayed(W); })), hold: 2600 },
    ],
  },
];
