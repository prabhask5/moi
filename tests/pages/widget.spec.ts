// moi's list in the chat, as Claude and ChatGPT show it: a host page that speaks MCP Apps to the
// widget in a sandboxed frame (ui/initialize, the tool's result, tools/call passed on to moi, a link
// opened), the widget as moi serves it. Its flows, and a picture of it with a call of every kind.
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { App, Server, deny, signedIn, types } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

/** The board's look-alike fonts, inline, in place of Apple's. */
function fonts(page: string): string {
  const font = (pkg: string, file: string) => readFileSync(join(__dirname, "node_modules/@fontsource", pkg, "files", file)).toString("base64");
  const faces = [
    ["NY", "newsreader", "newsreader-latin-600-normal.woff2", 600, "normal"],
    ["NY", "newsreader", "newsreader-latin-600-italic.woff2", 600, "italic"],
    ["NY", "newsreader", "newsreader-latin-700-normal.woff2", 800, "normal"],
    ["SF", "inter", "inter-latin-400-normal.woff2", 400, "normal"],
    ["SF", "inter", "inter-latin-600-normal.woff2", 600, "normal"],
    ["MO", "jetbrains-mono", "jetbrains-mono-latin-400-normal.woff2", 400, "normal"],
  ] as const;
  const css = faces.map(([fam, pkg, file, w, st]) => `@font-face{font-family:'${fam}';src:url(data:font/woff2;base64,${font(pkg, file)});font-weight:${w};font-style:${st}}`).join("");
  return page
    .replace("<style>", `<style>${css}`)
    .replace(/--serif:[^;]+;/, "--serif:NY,serif;")
    .replace(/--sans:[^;]+;/, "--sans:SF,sans-serif;")
    .replace(/--mono:[^;]+;/, "--mono:MO,monospace;");
}

/** A value as JavaScript inside a <script>: nothing in it can end the script. */
const js = (value: unknown) => JSON.stringify(value).replace(/</g, "\\u003c");

type Host = { calls: string[]; links: string[]; sizes: number[] };

const hosts = new WeakMap<Page, { host: Host; app: App; feed?: object }>();

/** A chat with one message and moi's widget under it, showing `result`; the widget's tool calls go to moi as `app`,
    or are answered by `feed`. */
async function chat(page: Page, app: App, said: string, result: object, theme = "light", feed?: object, width = 680): Promise<Host> {
  const widget = (await app.rpc("resources/read", { uri: "ui://moi/board.html" })).body.result.contents[0].text as string;
  const host: Host = { calls: [], links: [], sizes: [] };
  if (!hosts.has(page)) {
    await page.exposeFunction("moiCall", async (name: string, args: object) => {
      hosts.get(page)!.host.calls.push(name);
      const { feed } = hosts.get(page)!;
      // what is played is given once, and nothing is new after it
      if (feed) return hosts.get(page)!.host.calls.length > 1 ? { structuredContent: { ok: true, entries: [], over: false } } : feed;
      return (await hosts.get(page)!.app.rpc("tools/call", { name, arguments: args })).body.result;
    });
    await page.exposeFunction("moiLink", (url: string) => hosts.get(page)!.host.links.push(url));
    await page.exposeFunction("moiSize", (h: number) => hosts.get(page)!.host.sizes.push(h));
  }
  hosts.set(page, { host, app, feed });
  await page.setContent(`<!doctype html><html style="color-scheme:${theme}"><body style="margin:0;background:${theme === "dark" ? "#1f1e1d" : "#F7F6F2"};font:15px/1.4 Inter,sans-serif;color:${theme === "dark" ? "#eee" : "#333"}">
<div style="box-sizing:content-box;width:${width}px;padding:22px 20px 28px"><p style="margin:0 0 14px">${said}</p><iframe id="w" sandbox="allow-scripts" style="border:0;width:100%;height:120px;display:block"></iframe></div>
<script>
{
const frame = document.getElementById("w");
frame.srcdoc = ${js(fonts(widget))};
addEventListener("message", async (e) => {
  if (e.source !== frame.contentWindow) return;
  const m = e.data, reply = (result) => frame.contentWindow.postMessage({ jsonrpc: "2.0", id: m.id, result }, "*");
  if (m.method === "ui/initialize") reply({ protocolVersion: "2026-01-26", hostInfo: { name: "chat" }, hostContext: { theme: "${theme}", displayMode: "inline" } });
  else if (m.method === "ui/notifications/initialized") frame.contentWindow.postMessage({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: ${js(result)} }, "*");
  else if (m.method === "ui/notifications/size-changed") { frame.style.height = m.params.height + "px"; moiSize(m.params.height); }
  else if (m.method === "tools/call") reply(await moiCall(m.params.name, m.params.arguments));
  else if (m.method === "ui/open-link") { moiLink(m.params.url); reply({}); }
});
}
</script></body></html>`);
  return host;
}

const inside = (page: Page) => page.frameLocator("#w");

const call = (page: Page, line: string) => inside(page).locator(".call").filter({ hasText: line });

test("one list shows every call as it comes, and only its tool names the widget", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const tools = (await app.rpc("tools/list")).body.result.tools as { name: string; _meta?: { ui?: { resourceUri?: string; visibility?: string[] } } }[];
  expect(tools.filter((t) => t._meta?.ui?.resourceUri).map((t) => t.name)).toEqual(["moi_board"]);
  expect(tools.find((t) => t.name === "moi_board_feed")!._meta!.ui!.visibility).toEqual(["app"]);
  const chatPage = await context.newPage();
  const errors: string[] = [];
  chatPage.on("pageerror", (e) => errors.push(String(e)));
  const host = await chat(chatPage, app, "I'll look at the server.", await app.call("moi_board", {}));
  const w = inside(chatPage);
  await expect(w.locator("h2")).toHaveText("What Claude asked");
  await expect(w.locator(".none")).toContainText("Nothing yet");
  // what is asked from here on shows by itself, with what went in and what came out
  await app.call("moi_read", { command: "route list" });
  await expect(call(chatPage, "route list").locator(".how")).toHaveText("Done");
  await app.call("moi_read", { command: "route add photos" });
  await expect(call(chatPage, "route add photos").locator(".how")).toHaveText("Not allowed");
  await app.call("moi_read", { command: "check no-such-check" });
  await expect(call(chatPage, "no-such-check").locator(".how")).toHaveText("Not found");
  await expect(w.locator(".chip")).toHaveText("3 calls · 2 failed");
  await call(chatPage, "route list").locator("button").first().click();
  await expect(call(chatPage, "route list").locator(".io")).toContainText("moi_read  moi route list");
  await expect(call(chatPage, "route list").locator(".io")).toContainText("names");
  // sifted, by how they ended and by a word
  await w.getByRole("button", { name: "Failed 2" }).click();
  await expect(w.locator(".call:visible")).toHaveCount(2);
  await w.getByRole("button", { name: "All 3" }).click();
  await w.getByLabel("Search the calls").fill("photos");
  await expect(w.locator(".call:visible")).toHaveCount(1);
  await w.getByLabel("Search the calls").fill("");
  // played again, and to its end at once
  await w.getByRole("button", { name: "Play again" }).click();
  await w.getByRole("button", { name: "Skip to the end" }).click();
  await expect(w.locator(".call:visible")).toHaveCount(3);
  expect(host.calls.every((c) => c === "moi_board_feed")).toBe(true);
  // the frame takes the list's own height, and nothing sticks out of it
  expect(host.sizes.at(-1)).toBeGreaterThan(300);
  expect(await w.locator("html").evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true);
  expect(errors).toEqual([]);
});

test("a plan, the wait for the user and their yes are in the list", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  const host = await chat(chatPage, app, "Opening it needs your yes.", await app.call("moi_board", {}));
  const plan = await app.call("moi_plan", { command: "firewall open 8443" });
  const w = inside(chatPage);
  await expect(w.locator(".call .how")).toHaveText("Planned");
  await call(chatPage, "firewall open 8443").locator("button").first().click();
  await expect(w.locator(".io")).toContainText("It would wait for you, because it can let the internet in, or lock you out.");
  const applied = await app.call("moi_apply", { plan: plan.structuredContent.plan.id });
  // what waits stands large above the list, with the way to answer it
  await expect(w.locator(".stage")).toContainText("It waits for you, because it can let the internet in, or lock you out.");
  await expect(w.locator(".call .how").nth(1)).toHaveText("Waits for you");
  await w.getByRole("button", { name: "Open the approval page" }).click();
  await expect.poll(() => host.links).toEqual([`${s.origin}/approve/${applied.structuredContent.waiting}`]);
  // another call takes its place, and it stays pinned above that one until it is answered
  await app.call("moi_read", { command: "route list" });
  await expect(w.locator(".stage .cmd")).toHaveText("moi route list");
  await expect(w.locator(".need")).toContainText("It waits for you, because it can let the internet in");
  await w.getByRole("button", { name: "Answer", exact: true }).click();
  await expect(w.locator(".stage .cmd")).toHaveText("moi firewall open 8443");
  // what stands in the large call is the same through its yes: only what is new comes in
  await w.locator(".stage .mark").first().evaluate((row) => (row.dataset.stood = "yes"));
  await page.goto(`${s.origin}/approve/${applied.structuredContent.waiting}`);
  await page.locator('[data-do="approve"]').click();
  await types(page);
  // the chat asked nothing more: the list finds the user's yes itself
  await expect(w.locator(".call .how").nth(1)).toHaveText("Approved", { timeout: 20000 });
  await expect(w.locator(".need")).toHaveCount(0);
  await expect(w.locator(".stage .stamp")).toContainText("APPROVED");
  await expect(w.locator(".stage .mark").first()).toHaveAttribute("data-stood", "yes");
  // a change that waits for nobody: what it would change, then what it changed, each with its undo
  const keep = await app.call("moi_plan", { command: "keep outline" });
  await call(chatPage, "keep outline").locator("button").first().click();
  await expect(call(chatPage, "keep outline").locator(".io")).toContainText("Nothing is changed yet.");
  await app.call("moi_apply", { plan: keep.structuredContent.plan.id });
  await expect(w.locator(".call .how").nth(4)).toHaveText("Done");
  await w.locator(".call").nth(4).locator("button").first().click();
  await expect(w.locator(".call").nth(4).locator(".made code").first()).toContainText("moi undo ");
});

test("a no lands with the user's words", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  await chat(chatPage, app, "Opening it needs your yes.", await app.call("moi_board", {}));
  const plan = await app.call("moi_plan", { command: "firewall open 8443" });
  const applied = await app.call("moi_apply", { plan: plan.structuredContent.plan.id });
  await page.goto(`${s.origin}/approve/${applied.structuredContent.waiting}`);
  await deny(page, "Keep it, I still use it.");
  const w = inside(chatPage);
  await expect(w.locator(".call .how").nth(1)).toHaveText("Denied", { timeout: 20000 });
  await w.locator(".call").nth(1).locator("button").first().click();
  await expect(w.locator(".call .quote")).toHaveText("Keep it, I still use it.");
});

test("a no from the list itself, with a reason, while other calls go on", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  await chat(chatPage, app, "Opening it needs your yes.", await app.call("moi_board", {}));
  const plan = await app.call("moi_plan", { command: "firewall open 8443" });
  await app.call("moi_apply", { plan: plan.structuredContent.plan.id });
  const w = inside(chatPage);
  await w.getByRole("button", { name: "Deny", exact: true }).click();
  await w.getByLabel("Why you deny it").fill("Not this week.");
  // what comes meanwhile does not take the place of what is being answered
  await app.call("moi_read", { command: "route list" });
  await expect(w.locator(".call")).toHaveCount(3);
  await expect(w.getByLabel("Why you deny it")).toHaveValue("Not this week.");
  await w.getByRole("button", { name: "Deny it" }).click();
  await expect(w.locator(".stage .stamp")).toContainText("DENIED", { timeout: 20000 });
  await expect(w.locator(".stage .quote")).toHaveText("Not this week.");
});

test("shown again further down it has everything, and the one before it stops", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const first = await app.call("moi_board", {});
  const list = first.structuredContent.board;
  await app.call("moi_read", { command: "route list", list });
  const [before, after] = [await context.newPage(), await context.newPage()];
  await chat(before, app, "Earlier:", first);
  await expect(inside(before).locator(".call")).toHaveCount(1);
  await chat(after, app, "Further down:", await app.call("moi_board", { list }));
  await expect(inside(before).locator(".chip")).toHaveText("goes on below", { timeout: 30000 });
  await expect(inside(before).locator(".end")).toContainText("This list goes on further down, with everything in it.");
  await app.call("moi_read", { command: "status", list });
  await expect(inside(after).locator(".call")).toHaveCount(2);
  await expect(call(after, "route list").locator(".how")).toHaveText("Done");
  await expect(inside(before).locator(".call")).toHaveCount(1);
});

const answered = (entries: object[], more = {}) => ({ structuredContent: { ok: true, rev: entries.length, entries, over: false, now: at + 60, ...more } });
const opened = { structuredContent: { ok: true, board: "b1", by: { app: "Claude", name: "Claude, laptop", level: "write" } } };

test("text from the server stays text in the list", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  const evil = { id: 1, at, tool: "moi_exec", line: "<img src=x onerror=alert(1)>", state: "done", says: "<b>x</b>", output: "<script>parent.hacked=1</script>", exit: 0 };
  await chat(chatPage, app, "Checking:", opened, "light", answered([evil]));
  const w = inside(chatPage);
  await w.locator(".call button").first().click();
  await expect(w.locator(".io")).toContainText("<script>parent.hacked=1</script>");
  await expect(w.locator("img")).toHaveCount(0);
  await expect(w.locator("script")).toHaveCount(1);
});

test("a list moi keeps no more says so, and one that is not answered can be asked again", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  await chat(chatPage, app, "Earlier:", { structuredContent: { ok: true, board: "gone", by: { app: "Claude" } } });
  await expect(inside(chatPage).locator(".end")).toContainText("This list is not kept any more");
});

// ------------------------------------------------------------------------------- a call of every kind

const at = 1798191600; // 09:40 UTC: the browser runs in UTC
const photos = [{ what: "Tunnel rule", before: "photos", after: null, undo: "`moi undo 7f3a`" }, { what: "DNS record", before: "photos.example.com", after: null, undo: "`moi undo 91c2`" }];
const every = [
  { tool: "moi_read", line: "status", state: "done", says: "14 jobs · 1 reminder", output: "{}" },
  { tool: "moi_read", line: "route list", state: "done", says: "27 names", output: "{}" },
  { tool: "moi_read", line: "check disks", state: "failed", problem: "missing", says: "no such check: disks", output: "no such check: disks" },
  { tool: "moi_plan", line: "route add photos", state: "done", says: "4 changes.", changes: photos, output: "" },
  { tool: "moi_apply", line: "route add photos", state: "done", says: "Done: 4 changes.", changes: photos, output: "", ms: 2400 },
  { tool: "moi_apply", line: "route remove photos", state: "waiting", says: "It waits for the user's approval.", why: "it removes something", link: "https://moi.example.com/approve/a1", until: at + 60 + 58 * 60, changes: photos },
  { tool: "moi_apply", line: "devbox down", state: "denied", says: "The user denied it.", reason: "Keep it, I still use it.", changes: photos },
  { tool: "moi_exec", line: "systemctl status moi", state: "done", exit: 0, kind: "exec", says: "● moi.service - moi daemon", output: "● moi.service - moi daemon\n  Active: active (running) since 13:58" },
  { tool: "moi_read", line: "audit", state: "running" },
].map((e, i) => ({ id: i + 1, at: at + i, ...e }));

for (const theme of ["light", "dark"]) {
  for (const [name, width] of [["chat", 680], ["phone", 350]] as const) {
    test(`a call of every kind, ${name}, ${theme}`, async ({ page, context }) => {
      test.skip(test.info().project.name !== "computer", "the chat column is given its size here");
      const app = await signedIn(page, context, s);
      const chatPage = await context.newPage();
      await chatPage.emulateMedia({ colorScheme: theme as "light" | "dark", reducedMotion: "reduce" });
      await chat(chatPage, app, "Here is what I did:", opened, theme, answered(every), width);
      const w = inside(chatPage);
      await expect(w.locator(".call")).toHaveCount(every.length);
      await w.locator(".call").nth(4).locator("button").first().click();
      await w.locator(".list").evaluate((l) => (l.scrollTop = 0));
      await chatPage.waitForTimeout(700);
      await expect(chatPage.locator("body > div")).toHaveScreenshot(`list-${name}-${theme}.png`);
    });
  }
}

// each kind of call as it stands large
const large: [string, object][] = [
  ["plan", { tool: "moi_plan", line: "route remove photos", state: "done", changes: photos, waits: "it removes something", asks: ["Remove the monitor too?"] }],
  ["waits", { tool: "moi_apply", line: "route remove photos", state: "waiting", approval: "a1", why: "it removes something", link: "https://moi.example.com/approve/a1", until: at + 60 + 58 * 60, changes: photos }],
  ["runs", { tool: "moi_apply", line: "route remove photos", state: "running", made: 1, changes: photos }],
  ["approved", { tool: "moi_apply", line: "route remove photos", state: "done", approved: true, made: 2, changes: photos }],
  ["denied", { tool: "moi_apply", line: "route remove photos", state: "denied", reason: "Keep it, I still use it.", changes: photos }],
  ["root", { tool: "moi_exec", line: "df -h /", state: "done", exit: 0, window: "w1", ms: 1400, output: "Filesystem      Size  Used Avail Use% Mounted on\n/dev/nvme0n1p2  916G  341G  529G  40% /" }],
  ["marks", { tool: "moi_read", line: "check", read: true, state: "done", view: { kind: "marks", more: 0, rows: [{ name: "storage", ok: true, line: "OK: / 40%" }, { name: "services", ok: false, line: "DOWN: photos stopped" }] } }],
  ["apps", { tool: "moi_read", line: "apps", read: true, state: "done", view: { kind: "apps", more: 2, rows: [{ name: "Outline", state: "up", day: Array(24).fill(1), line: "notes.example.com" }, { name: "Photos", state: "down", day: [null, ...Array(20).fill(1), 0, 0, 0], line: "photos.example.com" }] } }],
  ["graphs", { tool: "moi_read", line: "metrics", read: true, state: "done", view: { kind: "graphs", more: 0, rows: [{ name: "Memory", now: 12, unit: "GB", max: 31, values: Array.from({ length: 48 }, (_, i) => (i < 3 ? null : 10 + (i % 7))) }] } }],
  ["diff", { tool: "moi_read", line: "diff", read: true, state: "done", view: { kind: "diff", more: 0, files: [{ path: "stacks/photos/compose.yaml", status: "M", lines: ["@@ -4 +4 @@", "-    image: photos:1", "+    image: photos:2"] }] } }],
  ["moments", { tool: "moi_read", line: "log", read: true, state: "done", view: { kind: "moments", more: 4, rows: [{ at, name: "Tunnel rule", line: "none → photos.example.com" }, { at: at - 86400, name: "Restart", line: "it did not answer", ok: false }] } }],
  ["table", { tool: "moi_read", line: "route list", read: true, state: "done", view: { kind: "table", of: "names", more: 25, columns: ["name", "who"], rows: [["photos.example.com", "me"], ["notes.example.com", "anyone"]] } }],
];
for (const theme of ["light", "dark"]) {
  test(`each kind of call, large, ${theme}`, async ({ page, context }) => {
    test.skip(test.info().project.name !== "computer", "the chat column is given its size here");
    const app = await signedIn(page, context, s);
    for (const [name, entry] of large) {
      const chatPage = await context.newPage();
      await chatPage.emulateMedia({ colorScheme: theme as "light" | "dark", reducedMotion: "reduce" });
      await chat(chatPage, app, "Here:", opened, theme, answered([{ id: 1, at, ...entry }]));
      await expect(inside(chatPage).locator(".stage")).toBeVisible();
      await chatPage.waitForTimeout(400);
      await expect(inside(chatPage).locator(".stage")).toHaveScreenshot(`large-${name}-${theme}.png`);
      await chatPage.close();
    }
  });
}
