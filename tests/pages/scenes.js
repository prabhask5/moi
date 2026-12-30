// The single states and movements of the app that the tests look at, each by its name: a scene starts from the
// demo's fresh server, `set` changes it, `at` is the page, `play` does what a person or the server would do
// next. It runs in the page (demo.ts), beside the demo's own files. ARCHITECTURE.md § Testing.
(({ APPROVAL, AS_ROOT, START, needing }, { $, $$, calm, pause }) => {
const media = (W) => W.apps[0], down = (W, id) => (W.needs = W.needs.filter((n) => n.id !== id));
const well = (W) => {
  W.needs = [];
  Object.assign(media(W), { state: "up", since: null });
};
/** Media is down with its container running, as the design has it: every check of the server is well. */
const runs = (W) => (W.apps[0].why = "It answers 502.");
const refused = (W) => {
  Object.assign(W.secrets.list[0], { state: "refused", since: START - 3 * 86400 });
  W.secrets.list[0].replace.why = "devbox uses it to open pull requests. The one you have was refused on Monday.";
  W.needs.splice(2, 0, needing("github"));
};
const rootOn = (W) => {
  W.mcp.windows = [{ grant: "laptop", kind: "root", name: "Claude, laptop", from: START - 2880, until: START + 11550, changes: 0 }];
};
const waits = (more) => (W) => Object.assign((W.approval = APPROVAL()), more);
const setup = (step, more = {}) => (W) => (W.setup = { step, until: START + 710, ...more });
const s = (id, name, note, at, o = {}) => ({ id, name, note, at, ...o });

const GROUPS = [
  ["Opening", [
    s("opens", "moi opens", "The television is switched on; its stars open onto Home. A tap goes there at once.", "/", { opens: true }),
    s("signin", "The passcode", "Any six digits are right here, but 111111.", "/signin", { out: true }),
    s("signin-plays", "The right one", "Each digit changes the lock's inks; the shackle springs up.", "/signin", { out: true, play: async (h) => (await h.rest(700), h.keys("402711")) }),
    s("signin-key", "With a passkey", "", "/signin", { out: true, play: async (h) => (await h.rest(900), h.tap("Use a passkey")) }),
    s("signin-wrong", "Not that one", "The lock and the dots shake.", "/signin", { out: true, play: async (h) => (await h.rest(500), h.keys("111111")) }),
    s("signin-waits", "Too many wrong ones", "It counts down.", "/signin", { out: true, set: (W) => (W.until = START + 40) }),
  ]],
  ["Setting up a device", [
    s("set-1", "1. The Home Screen", "In Safari on an iPhone.", "/setup/demo", { out: true, set: setup(1) }),
    s("set-2", "2. Your passcode", "The link works once, for ten minutes.", "/setup/demo", { out: true, set: setup(2) }),
    s("set-3", "3. Let it ring", "iOS asks, then a test push is sent.", "/setup/demo", { out: true, set: setup(3) }),
    s("set-no", "It didn't ring", "The push was not allowed.", "/setup/demo", { out: true, set: setup(3, { refused: "Notifications are off for moi. In Settings, Notifications, moi, turn them on, then try again." }) }),
    s("set-4", "It rang", "Every step is done.", "/setup/demo", { out: true, set: setup(4, { rang: 1.2 }) }),
    s("set-all", "The three steps, played", "From the link to Home.", "/setup/demo", { out: true, set: setup(2), play: async (h) => (await h.rest(900), await h.keys("402711"), await h.rest(1100), await h.keys("402711"), await h.rest(2600), await h.tap("Not now"), await h.rest(900), await h.tap("Allow pushes"), await h.rest(2600), h.tap("Open moi")) }),
    s("set-gone", "The link no longer works", "Used, or older than ten minutes.", "/setup/demo", { out: true, set: (W) => (W.setup = { gone: true }) }),
  ]],
  ["Home", [
    s("home", "Things need you", "One telephone in colour for each; their inks shake out of register, twice.", "/"),
    s("home-new", "Something new needs you", "It arrives while you look: its row comes in, its telephone is inked.", "/", { set: (W) => down(W, "photos"), play: async (h) => (await h.rest(1600), h.change((W) => W.needs.unshift(needing("photos")))) }),
    s("home-down", "An app goes down", "While you look.", "/", { set: (W) => well(W), play: async (h) => (await h.rest(1600), h.change((W) => (Object.assign(media(W), { state: "down", since: START }), W.needs.push(needing("media"))))) }),
    s("home-none", "Nothing needs you", "No telephone has its colour.", "/", { set: (W) => (well(W), (W.mcp.windows = [])) }),
    s("home-one", "The last one goes", "Keep it: the row leaves, the headline changes.", "/", { set: (W) => (well(W), W.needs.push(needing("old"))), play: async (h) => (await h.rest(1500), h.tap("Keep it")) }),
    s("home-old", "Removing something old", "It asks for your passcode first.", "/", { play: async (h) => (await h.rest(1200), await h.tap("Remove it"), await h.rest(1200), h.keys("402711")) }),
    s("home-secret", "A secret is refused", "Home says so, and Server too.", "/", { set: refused }),
    s("home-wrong", "Something moi can't repair", "With the command that helps.", "/", { set: (W) => W.needs.splice(1, 0, { id: "cf", kind: "wrong", icon: "tunnel", inks: "c", title: "The tunnel isn't connected", note: "nobody outside can open your apps", command: "moi doctor --fix" }) }),
    s("home-many", "Many things at once", "Up to eight telephones.", "/", { set: (W) => (refused(W), W.needs.push({ id: "big", kind: "asks", icon: "ticket", title: "Code 4 → 5 is a big step", note: "its own notes say what changes", yes: "Take it", no: "Not now" }, { id: "disk", kind: "wrong", icon: "bricks", title: "The media disk is nearly full", note: "93 % of 4 TB", go: "/server/metrics" })) }),
    s("home-jump", "Memory jumps", "The newest edge rises, a swell goes back through the dots.", "/", { play: async (h) => (h.scroll(400), await h.rest(2600), h.jump({ mem: 1, cpu: 0.8 })) }),
    s("home-phone", "No phone can ring", "Shown until one can.", "/", { set: (W) => (W.settings.none_rings = true) }),
    s("link", "The context link", "Dots fly into the icon, it becomes a tick, a note slides up.", "/", { play: async (h) => (await h.rest(1200), h.press('[data-do="link"]')) }),
    s("link-revoked", "The link, revoked", "From the note itself.", "/", { play: async (h) => (await h.rest(900), await h.press('[data-do="link"]'), await h.rest(2200), h.tap("Revoke")) }),
  ]],
  ["The server is away", [
    s("boot", "After a reboot", "An app gets its inks when it answers. Nothing rings for 10 minutes.", "/", { set: (W) => booting(W), play: (h) => boots(h) }),
    s("boot-one", "One doesn't come back", "It rings once, 10 minutes after.", "/", { set: (W) => (booting(W), W.apps.forEach((a, i) => (a.state = i ? "up" : "down")), (W.boot.done = START)) }),
    s("lost", "Not answering", "What was there last stays, in gray.", "/", { play: async (h) => (await h.rest(900), h.lose()) }),
    s("lost-found", "It answers again", "Everything is new again.", "/apps", { play: async (h) => (await h.rest(700), h.lose(), await h.rest(3600), h.find()) }),
    s("lost-first", "Opened, and nothing answers", "The page you asked for comes as soon as moi does.", "/apps", { set: (W) => (W.away = true), play: async (h) => (h.lose(), await h.rest(5200), h.find()) }),
    s("stopped", "moi has stopped", "The server runs, moi doesn't. Terminal opens all the same.", "/", { set: (W) => (W.stopped = true) }),
  ]],
  ["Pushes", [
    s("push", "The pushes", "As the phone shows them. A tap opens the right page.", "/", { lock: true }),
    s("push-asks", "A session asks", "On the lock screen, then its page.", "/", { lock: 1, play: async (h) => (await h.rest(2600), h.press(".push")) }),
    s("push-ends", "A window ends", "10 minutes before, and when it has ended.", "/", { lock: 2 }),
    s("push-boot", "After a reboot", "What is still down after 10 minutes.", "/", { lock: 3 }),
    s("push-code", "A new sign-in, and five wrong passcodes", "Every device rings.", "/", { lock: 4 }),
  ]],
  ["Approving", [
    s("ask", "The question", "One white print for each change: nothing is made yet.", "/approve/photos"),
    s("ask-opens", "Opening it", "Even dots, in the shape of what comes, on a slow line.", "/approve/photos", { slow: 1600 }),
    s("ask-yes", "Yes", "The passcode, each change gets its inks, the stamp lands.", "/approve/photos", { play: async (h) => (await h.rest(1300), await h.tap("Approve"), await h.rest(900), h.keys("402711")) }),
    s("ask-window", "Yes, and 4 hours without asking", "Opens a write window for this session.", "/approve/photos", { set: (W) => (W.mcp.windows = []), play: async (h) => (await h.rest(1300), await h.tap("4 h"), await h.rest(600), h.tap("Approve")) }),
    s("ask-deny", "Denying", "With a reason if you like.", "/approve/photos", { play: async (h) => (await h.rest(1200), h.tap("Deny")) }),
    s("ask-no", "Denied", "The colour comes off, the stamp lands. Nothing changed.", "/approve/photos", { play: async (h) => (await h.rest(1100), await h.tap("Deny"), await h.rest(700), h.write("textarea", "Keep photos, I still share albums from it."), await h.rest(500), h.press('[data-do="deny"]')) }),
    s("ask-done", "Done", "With a code to undo each.", "/approve/photos", { set: waits({ state: "done", took: 1.8, answered: START + 60 }) }),
    s("ask-denied", "Denied, as it stays", "", "/approve/photos", { set: waits({ state: "denied", reason: "Keep photos, I still share albums from it.", answered: START + 60 }) }),
    s("ask-secret", "A secret is needed", "You type it here. The chat never sees it.", "/approve/photos", { set: waits({ asks: "Run moi init domain?", command: "init domain", window: false, where: "at Cloudflare and here", secrets: [{ name: "cloudflare", title: "A new Cloudflare token", label: "Cloudflare API token", permissions: "Zone read, DNS edit, Tunnel edit", link: "https://dash.cloudflare.com/profile/api-tokens" }] }) }),
    s("ask-moved", "The server changed", "Here is the new plan.", "/approve/photos", { set: (W) => (waits({ moved: "Someone paused the Photos monitor at 09:40. It's one change fewer." })(W), (W.approval.changes[2] = { ...W.approval.changes[2], dropped: true, note: "already paused" })) }),
    s("ask-root", "A command as root", "All of it, as it will run.", "/approve/photos", { set: (W) => (W.approval = AS_ROOT()) }),
    s("ask-answers", "The session answered", "What moi asked, and what Claude said for you.", "/approve/photos", { set: waits({ answers: [{ question: "The public name photos.example.com: Take it away?", answer: "yes", given: true }, { question: "Its monitor in Uptime Kuma: Delete it with its history?", answer: "no", given: true }] }) }),
    s("ask-late", "It ran out", "After an hour. Print after print loses its colour.", "/approve/photos", { set: waits({ state: "expired", until: START - 60 }) }),
    s("ask-fails", "It stops half way", "What was made can be undone.", "/approve/photos", { set: (W) => (waits({})(W), (W.failsAt = 2)), play: async (h) => (await h.rest(900), h.tap("Approve")) }),
    s("ask-ended", "The session has ended", "Before you answered.", "/approve/photos", { set: waits({ state: "ended" }) }),
    s("ask-missing", "No such question", "An old link.", "/approve/older"),
    s("ask-elsewhere", "Answered on another device", "It closes on all of them.", "/approve/photos", { play: async (h) => (await h.rest(1800), h.change((W) => Object.assign(W.approval, { state: "denied", answered: START, reason: "" }))) }),
  ]],
  ["Apps", [
    s("apps", "Apps", "What is down comes first.", "/apps"),
    s("apps-well", "All are up", "", "/apps", { set: (W) => (well(W), W.apps.forEach((a) => (a.next = null))) }),
    s("apps-up", "One comes back", "Rows slide past each other, their dots fill.", "/apps", { play: async (h) => (await h.rest(1600), h.change((W) => well(W))) }),
    s("apps-falls", "One goes down", "It shakes, and loses its inks.", "/apps", { set: (W) => well(W), play: async (h) => (await h.rest(1600), h.change((W) => (Object.assign(W.apps[2], { state: "down", since: START, why: "It answers 502." }), (W.apps[2].day[23] = 0)))) }),
    s("apps-restart", "Restart", "It asks once, waits in dots, and is printed again.", "/apps", { play: async (h) => (await h.rest(1100), await h.press('[data-do="restart"][data-on="media"]'), await h.rest(1100), h.press('[data-do="restart!"]')) }),
    s("apps-update", "Update", "A line of dots fills with each step.", "/apps", { play: async (h) => (await h.rest(1100), h.press('[data-do="update"]')) }),
    s("apps-all", "Update all", "The page goes to each app in turn.", "/apps", { set: (W) => well(W), play: async (h) => (await h.rest(1100), h.tap("Update all")) }),
    s("apps-mute", "Mute", "Only while it is down.", "/apps", { play: async (h) => (await h.rest(1000), await h.press('[data-do="mute"]'), await h.rest(1200), h.tap("1 hour")) }),
    s("apps-states", "Every state of a card", "Down, starting, updating, stopped, not watched, up.", "/apps", { set: (W) => (Object.assign(W.apps[1], { state: "updating", work: { step: "Copying its data", done: 0.45 } }), Object.assign(W.apps[2], { state: "starting", work: { step: "Starting it", done: 0.6 } }), (W.apps[3].state = "stopped"), (W.apps[4].state = "unwatched"), (W.apps[5].day = W.apps[5].day.map((v, i) => (i < 9 ? null : v)))) }),
    s("apps-many", "Twenty apps", "Their prints stand in more rows.", "/apps", { set: (W) => { const names = ["Albums", "Bakery", "Chess", "Diary", "Events", "Films", "Garden", "House", "Ideas", "Jobs", "Kitchen", "Letters", "Maps", "News"]; W.apps.push(...names.map((n, i) => ({ ...W.apps[1 + (i % 5)], id: n.toLowerCase(), name: n, order: 6 + i, address: `${n.toLowerCase()}.example.com`, next: null, inks: "acdefhb"[i % 7] }))); } }),
    s("apps-none", "No app yet", "", "/apps", { set: (W) => ((W.apps = []), (W.needs = [])) }),
    s("app", "An app's page", "Its print grows into the page's picture.", "/apps", { play: async (h) => (await h.rest(900), h.press('[data-k="app-photos"]')) }),
    s("app-page", "An app, everything about it", "", "/apps/photos"),
    s("app-down", "One that is down", "", "/apps/media"),
    s("app-stop", "Stop", "It asks once.", "/apps/notes", { play: async (h) => (await h.rest(1000), await h.tap("Stop"), await h.rest(1100), h.press('[data-do="stop!"]')) }),
    s("app-watch", "Stop watching", "Its monitor is paused.", "/apps/radio", { play: async (h) => (await h.rest(1000), h.tap("Stop watching")) }),
    s("app-tool", "One another tool made", "No Update; the page says whose it is.", "/apps/radio", { set: (W) => Object.assign(W.apps[4], { by: "a deploying tool", updates: false }) }),
    s("app-missing", "No such app", "", "/apps/older"),
  ]],
  ["Terminal", [
    s("term", "Opening Terminal", "The blurred screen comes into focus. Type: ls, moi status, clear, exit.", "/terminal", { asks: true }),
    s("term-run", "A command", "", "/terminal", { play: async (h) => (await h.rest(1400), h.types("moi status\r")) }),
    s("term-exit", "exit", "The session ends, a new one opens at once.", "/terminal", { play: async (h) => (await h.rest(1400), h.types("exit\r")) }),
    s("term-typed", "From another page", "Open in Terminal types the command. You press return.", "/", { set: (W) => (W.stopped = true), play: async (h) => (await h.rest(1200), h.tap("Open in Terminal")) }),
    s("term-lost", "The connection is lost", "It comes back by itself; nothing in the shell stops.", "/terminal", { play: async (h) => (await h.rest(1500), h.cut()) }),
    s("term-wrong", "The shell doesn't open", "It says why, and tries again.", "/terminal", { play: async (h) => (await h.rest(3600), h.cut("Tmux, which keeps the session, did not answer.")) }),
    s("term-away", "After 15 minutes away", "", "/terminal", { asks: "away" }),
  ]],
  ["MCP", [
    s("mcp", "MCP", "One print for each session.", "/mcp-sessions"),
    s("mcp-acts", "Activity", "Every call, newest first.", "/mcp-sessions", { play: async (h) => (await h.rest(900), h.tap("Activity")) }),
    s("mcp-end", "A session ends", "The dots shrink away from your finger, the others close up.", "/mcp-sessions", { play: async (h) => (await h.rest(1100), h.press('[data-do="end:grant"][data-on="checks"]')) }),
    s("mcp-begins", "A session begins", "The prints make room.", "/mcp-sessions", { play: async (h) => (await h.rest(1300), h.change((W) => W.mcp.grants.push({ id: "new", name: "Claude, tablet", level: "plan", until: START + 30 * 86400 }))) }),
    s("mcp-root", "Root is turned on", "1, 4 or 12 hours, with your passcode.", "/mcp-sessions", { set: (W) => ((W.mcp.windows = []), (W.mcp.grants[0].level = "exec")), play: async (h) => (await h.rest(900), h.scroll(320), await h.rest(600), await h.tap("Turn it on"), await h.rest(900), h.keys("402711")) }),
    s("root", "A root window", "Each command types itself out, its code pops, a swell goes through the match.", "/mcp-sessions/laptop/root", { set: rootOn, play: (h) => h.commands() }),
    s("root-end", "It is ended", "", "/mcp-sessions/laptop/root", { set: rootOn, play: async (h) => (await h.rest(1200), h.tap("End it now")) }),
    s("writes", "A write window", "Every write, live.", "/mcp-sessions/laptop/writes"),
    s("writes-more", "1 hour more", "The dots of time fill up again.", "/mcp-sessions/laptop/writes", { play: async (h) => (await h.rest(1200), h.tap("1 hour more")) }),
    s("window-over", "A window that has ended", "", "/mcp-sessions/laptop/root"),
    s("mcp-one", "One session", "Its print is as wide as the page.", "/mcp-sessions", { set: (W) => ((W.mcp.grants = W.mcp.grants.slice(0, 1)), (W.mcp.windows = [])) }),
    s("mcp-few", "Only three calls yet", "The other prints wait for theirs.", "/mcp-sessions", { set: (W) => (W.mcp.calls = W.mcp.calls.slice(0, 3)), play: async (h) => (await h.rest(900), h.tap("Activity")) }),
    s("mcp-none", "Nobody can use moi", "", "/mcp-sessions", { set: (W) => ((W.mcp.grants = []), (W.mcp.windows = [])) }),
    s("mcp-only", "Only the MCP server", "What moi init mcp sets up: no tabs.", "/mcp-sessions", { set: (W) => ((W.pages = "mcp"), (W.needs = [needing("photos")])) }),
    s("add", "Adding the connector", "What it may do, where, until when, and its name.", "/oauth/authorize", { out: true }),
    s("add-yes", "Allowed", "", "/oauth/authorize", { out: true, play: async (h) => (await h.rest(900), await h.press('.level:nth-child(1)'), await h.rest(700), await h.press('.level:nth-child(3)'), await h.rest(700), h.tap("Allow")) }),
  ]],
  ["Server", [
    s("server", "Server", "A card for each thing moi looks after.", "/server", { set: runs }),
    s("server-bad", "One secret is refused", "The first line says what is wrong.", "/server", { set: (W) => (runs(W), refused(W)) }),
    s("server-worse", "Several things are wrong", "", "/server", { set: (W) => (refused(W), (W.backups.failed = FAILED()), Object.assign(W.metrics.checks[1], { state: "down", why: "the media disk is 93 % full", up: 0.94 })) }),
    s("server-less", "A server with less", "No Beszel, AdGuard or devbox: no card.", "/server", { set: (W) => ((W.adguard = null), (W.devbox = null), Object.assign(W.metrics, { source: "moi", by_memory: [], by_cpu: [] })) }),
    s("server-card", "A card becomes its page", "Its print grows into the page's picture.", "/server", { play: async (h) => (await h.rest(900), h.press('[data-k="hub-backups"]')) }),
    s("metrics", "Metrics", "All of it moves while you look.", "/server/metrics", { set: runs }),
    s("metrics-range", "Another time range", "One curve turns into the other.", "/server/metrics", { play: async (h) => { for (const r of ["7 d", "30 d", "1 h", "24 h"]) (await h.rest(1500), await h.tap(r)); } }),
    s("metrics-jump", "Load jumps", "", "/server/metrics", { play: async (h) => (await h.rest(2600), h.jump({ mem: 1, cpu: 1, heat: 1 })) }),
    s("metrics-own", "Without Beszel", "The last 24 hours, and how to get the rest.", "/server/metrics", { set: (W) => Object.assign(W.metrics, { source: "moi" }) }),
    s("metrics-bad", "A check fails", "", "/server/metrics", { set: (W) => Object.assign(W.metrics.checks[1], { state: "down", why: "the media disk is 93 % full", up: 0.94 }), play: (h) => h.scroll(2000) }),
    s("metrics-gap", "A number that can't be read", "A dash. Never an old number as if it were new.", "/server/metrics", { set: (W) => (W.gap = true) }),
    s("backups", "Backups", "", "/server/backups"),
    s("backups-now", "Back up now", "A safe is inked for each step, the line of dots goes on.", "/server/backups", { play: async (h) => (await h.rest(1100), h.tap("Back up now")) }),
    s("backups-bad", "One failed", "Which step, and why.", "/server/backups", { set: (W) => (W.backups.failed = FAILED()) }),
    s("backups-first", "No backup yet", "", "/server/backups", { set: (W) => Object.assign(W.backups, { last: null, runs: [] }) }),
    s("backups-new", "Never tested yet", "What runs once a week says when it first will.", "/server/backups", { set: (W) => Object.assign(W.backups.checks[1], { last: null }) }),
    s("adguard", "AdGuard", "", "/server/adguard"),
    s("adguard-long", "Long addresses", "They are never cut off; the site stands out.", "/server/adguard", { set: (W) => (W.adguard.most = [["d188b13e703dfc5932d61bf1c4e7a2.eu-1.service.devices.example.org", 48210], ["logs.eu-central-1.metrics.television.example.com", 20644], ["app-measurement.example.net", 9120], ["v10.events.data.example.co.uk", 804], ["ads.example.com", 77]]) }),
    s("adguard-wrong", "AdGuard, set up wrong", "One sentence, one command.", "/server/adguard", { set: (W) => Object.assign(W.adguard, { state: "wrong", wrong: { says: "Your router still sends everyone to another DNS server, so nothing is blocked.", title: "One change in your router", note: "This says where, step by step.", command: "moi init adguard" } }) }),
    s("secrets", "Secrets", "What uses each, and whether it works.", "/server/secrets"),
    s("secrets-show", "One is shown", "Dots turn into letters; a line of dots counts 30 seconds.", "/server/secrets", { play: async (h) => (await h.rest(900), h.press('[data-do="show"][data-on="adguard"]')) }),
    s("secrets-hide", "And hidden", "The letters turn back.", "/server/secrets", { play: async (h) => (await h.rest(600), await h.press('[data-do="show"][data-on="adguard"]'), await h.rest(4600), h.tap("Hide")) }),
    s("secrets-bad", "One is refused", "", "/server/secrets", { set: refused }),
    s("secrets-none", "One was never set", "", "/server/secrets", { set: (W) => (refused(W), (W.secrets.list[0].never = true), (W.secrets.list[0].since = null)) }),
    s("replace", "Replacing one", "", "/server/secrets/github", { set: refused }),
    s("replace-works", "It works", "The typed dots gather into the envelope.", "/server/secrets/github", { set: refused, play: async (h) => (await h.rest(900), h.write("input", "FAKE-new-token"), await h.rest(500), h.tap("Try it and save")) }),
    s("replace-fails", "It is refused", "The envelope shakes; the old one stays.", "/server/secrets/github", { set: refused, play: async (h) => (await h.rest(900), h.write("input", "wrong"), await h.rest(500), h.tap("Try it and save")) }),
    s("logs", "Logs", "Changes, each with Undo.", "/server/logs"),
    s("logs-undo", "Undo", "A line is drawn through it, the print loses its inks.", "/server/logs", { play: async (h) => (await h.rest(900), h.tap("Undo")) }),
    s("logs-jobs", "Jobs", "What moi ran by itself.", "/server/logs", { play: async (h) => (await h.rest(900), h.tap("Jobs")) }),
    s("devbox", "devbox, asleep", "", "/server/devbox", { set: (W) => Object.assign(W.devbox, { names: ["code.example.com", "dev.example.com"], home: ["code.home", "dev.home"] }) }),
    s("devbox-free", "devbox without a limit", "It may use all the memory there is.", "/server/devbox", { set: (W) => ((W.devbox.state = "awake"), (W.devbox.memory = [4.6e9, 0])) }),
    s("devbox-wakes", "It wakes", "Dots swell, then the inks go down.", "/server/devbox", { play: async (h) => (await h.rest(1000), h.tap("Wake it")) }),
    s("devbox-sleeps", "It goes to sleep", "The inks lift.", "/server/devbox", { set: (W) => (W.devbox.state = "awake"), play: async (h) => (await h.rest(1200), h.tap("Put it to sleep")) }),
    s("devbox-update", "It is updated", "", "/server/devbox", { play: async (h) => (await h.rest(1000), h.tap("Update")) }),
    s("devbox-down", "It doesn't answer", "", "/server/devbox", { set: (W) => (Object.assign(W.devbox, { state: "down", why: "Its machine runs, but nothing in it answers." }), Object.assign(W.devbox.checks[0], { state: "down", why: "no answer since 09:12", up: 0.98 })) }),
  ]],
  ["Settings", [
    s("settings", "Settings", "", "/settings"),
    s("settings-rings", "Notifications", "A test push.", "/settings/notifications", { play: async (h) => (await h.rest(900), h.tap("Test")) }),
    s("settings-link", "A link is ended", "", "/settings/links", { play: async (h) => (await h.rest(900), h.tap("End it")) }),
    s("settings-code", "Passcode and passkeys", "", "/settings/passcode"),
    s("settings-new", "Another passcode", "The one there is, a new one, and that one once more.", "/settings/passcode/new", { play: async (h) => (await h.rest(900), await h.keys("402711"), await h.rest(1000), await h.tap("Longer"), await h.rest(500), await h.keys("4829135"), await h.rest(1000), h.keys("4829135")) }),
    s("settings-devices", "Devices", "Signing one out is asked first.", "/settings/devices", { play: async (h) => (await h.rest(900), h.tap("Sign out")) }),
    s("settings-token", "A token is made", "", "/settings/tokens", { play: async (h) => (await h.rest(900), await h.tap("Make a token"), await h.rest(900), h.keys("402711")) }),
    s("settings-about", "About", "", "/settings/about"),
    s("wrong", "Something did not work", "A note says why.", "/apps", { set: (W) => (W.refuses = "Another change is running: a backup, for 40 s more."), play: async (h) => (await h.rest(1000), h.press('[data-do="update"]')) }),
  ]],
];
function FAILED() {
  return { title: "Not off this server", says: "Last night's copy stayed at home.", done: 2, steps: [["Databases", "4 dumped, 210 MB"], ["Files", "212 files, 1.2 GB"], ["To Cloudflare", "no answer for 10 min, at 03:31"], ["Check it", "not reached"]].map(([name, note]) => ({ name, note })) };
}
function booting(W) {
  W.boot = { at: START - 120, quiet_until: START + 480 };
  W.up_since = START - 120;
  W.needs = [];
  W.apps.forEach((a) => (a.state = "starting"));
}
function boots(h) {
  [0, 2, 1, 4, 3, 5].forEach((i, j) => h.at(900 + j * 750 + (j > 3 ? 900 : 0), () => h.change((W) => ((W.apps[i].state = "up"), j === 5 && (W.boot.done = START + 60)))));
}

/** What a scene plays with: presses without a finger, at once, and the server's side of things. */
const hands = (behind) => {
  const seen = () => $(".view:last-of-type .over-page:last-child") || $("#stage");
  const press = async (find) => {
    for (let i = 0; i < 40; i++) {
      const b = find().find((x) => x.getClientRects().length && !x.closest("[inert]") && !x.disabled);
      if (b) {
        const s = b.closest(".scroll"), r = b.getBoundingClientRect();
        if (s && (r.bottom > innerHeight - 150 || r.top < 130)) {
          s.scrollBy({ top: r.top - innerHeight / 2, behavior: calm() ? "auto" : "smooth" });
          await pause(500);
        }
        await pause(160);
        return b.click();
      }
      await pause(100);
    }
  };
  return {
    ...behind,
    rest: pause,
    tap: (words) => press(() => $$("button,[data-go]", seen()).filter((b) => b.textContent.trim().startsWith(words))),
    press: (what) => press(() => $$(what, seen())),
    keys: async (digits) => {
      for (const d of digits) (await press(() => $$(`[data-pad="${d}"]`, document.body)), await pause(90));
    },
    write: (what, words) => {
      const f = $(what, $("#stage"));
      if (f) f.value = words;
    },
    scroll: (y) => $(".view:last-of-type .scroll")?.scrollBy({ top: y, behavior: calm() ? "auto" : "smooth" }),
  };
};
return { scenes: GROUPS.flatMap(([, a]) => a), hands };
})
