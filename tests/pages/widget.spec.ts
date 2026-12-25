// moi's widget in the chat, as Claude and ChatGPT show it: a host page that speaks MCP Apps to the
// widget in a sandboxed frame (ui/initialize, the tool's result, tools/call passed on to moi, a link
// opened), the widget as moi serves it. Its flows, and a picture of each state the board draws.
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { App, Server, signedIn } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
const shots: string[] = [];
test.afterEach(async ({}, info) => {
  s.stop();
  const out: string[] = [];
  for (const name of shots) {
    let b = "";
    try { b = readFileSync(info.snapshotPath(name)).toString("base64"); } catch { continue; }
    const key = `${name.replace(".png", "")}-${info.project.name}-linux.png`;
    for (let i = 0; i < b.length; i += 8000) out.push(`DUMP ${key} ${i} ${b.slice(i, i + 8000)}`);
  }
  if (shots.length) { shots.length = 0; throw new Error(out.join("\n")); }
});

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

const hosts = new WeakMap<Page, { host: Host; app: App }>();

/** A chat with one message and moi's widget under it, showing `result`; the widget's tool calls go to moi as `app`. */
async function chat(page: Page, app: App, said: string, result: object, theme = "light"): Promise<Host> {
  const widget = (await app.rpc("resources/read", { uri: "ui://moi/answer.html" })).body.result.contents[0].text as string;
  const host: Host = { calls: [], links: [], sizes: [] };
  if (!hosts.has(page)) {
    await page.exposeFunction("moiCall", async (name: string, args: object) => {
      hosts.get(page)!.host.calls.push(name);
      return (await hosts.get(page)!.app.rpc("tools/call", { name, arguments: args })).body.result;
    });
    await page.exposeFunction("moiLink", (url: string) => hosts.get(page)!.host.links.push(url));
    await page.exposeFunction("moiSize", (h: number) => hosts.get(page)!.host.sizes.push(h));
  }
  hosts.set(page, { host, app });
  await page.setContent(`<!doctype html><html><body style="margin:0;background:${theme === "dark" ? "#1f1e1d" : "#F8F6F2"};font:17px/1.45 Inter,sans-serif;color:${theme === "dark" ? "#eee" : "#333"}">
<div style="width:620px;padding:28px 22px"><p style="margin:0 0 14px">${said}</p><iframe id="w" sandbox="allow-scripts" style="border:0;width:100%;height:120px;display:block"></iframe></div>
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

test("a plan, then the wait, then the user's yes changes the widget in place", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  const plan = await app.call("moi_plan", { command: "ssh down" });
  await chat(chatPage, app, "I'll plan it first.", plan);
  const w = inside(chatPage);
  await expect(w.locator(".tag")).toHaveText("moi · plan");
  await expect(w.locator("h2")).toHaveText("ssh down");
  await expect(w.locator(".chip")).toHaveText(/^not made yet · 15 min$/);
  await expect(w.locator(".foot")).toContainText("Waits for you: it removes something");
  const applied = await app.call("moi_apply", { plan: plan.structuredContent.plan.id });
  const host = await chat(chatPage, app, "Removing it needs your yes, so I've sent it to your phone.", applied);
  await expect(w.locator(".tag")).toHaveText("moi · waiting for you");
  await expect(w.locator(".q").first()).toHaveText("It waits because it removes something. Approve or deny on your phone, or here:");
  await w.locator("button.open").click();
  await expect.poll(() => host.links).toEqual([`${s.origin}/approve/${applied.structuredContent.waiting}`]);
  // the widget asks moi_wait itself; the yes on the phone lands in the chat
  await expect.poll(() => host.calls.length).toBeGreaterThan(0);
  await page.goto(`${s.origin}/approve/${applied.structuredContent.waiting}`);
  await page.click("button[value=approve]");
  await expect(w.locator(".tag")).toHaveText("moi · done", { timeout: 20000 });
  await expect(w.locator(".stamp")).toHaveText("APPROVED");
  await expect(w.locator(".foot")).toContainText("In moi log as Claude, this device (write, the real server)");
  expect(host.calls.every((c) => c === "moi_wait")).toBe(true);
  // the frame takes the widget's own height
  expect(host.sizes.at(-1)).toBeGreaterThan(150);
});

test("a no lands as DENIED with the reason, and what moi read shows as status", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const plan = await app.call("moi_plan", { command: "ssh down" });
  const applied = await app.call("moi_apply", { plan: plan.structuredContent.plan.id });
  const chatPage = await context.newPage();
  await chat(chatPage, app, "Removing it needs your yes.", applied);
  await page.goto(`${s.origin}/approve/${applied.structuredContent.waiting}`);
  await page.click("button[value=deny]");
  await page.fill("textarea[name=reason]", "Keep it, I still use it.");
  await page.click("button[value=deny]");
  const w = inside(chatPage);
  await expect(w.locator(".stamp")).toHaveText("DENIED", { timeout: 20000 });
  await expect(w.locator(".quote")).toHaveText("“Keep it, I still use it.”");
  const status = await app.call("moi_read", { command: "status" });
  await chat(chatPage, app, "Here's how the server stands:", status);
  await expect(w.locator(".tag")).toHaveText("moi · status");
  await expect(w.locator("h2")).toBeVisible();
});

test("text from the server stays text in the widget", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const chatPage = await context.newPage();
  const evil = { structuredContent: { ok: true, state: "done", kind: "exec", command: "<img src=x onerror=alert(1)>", output: "<script>parent.hacked=1</script>", exit: 0, seconds: 0, by: { server: "<b>x</b>" } } };
  await chat(chatPage, app, "Checking:", evil);
  const w = inside(chatPage);
  await expect(w.locator(".term")).toContainText("<script>parent.hacked=1</script>");
  await expect(w.locator("img")).toHaveCount(0);
  await expect(w.locator("script")).toHaveCount(1);
});

// ------------------------------------------------------------------------------- the board's states

const at = 1798191600; // 09:40 UTC, the board's clock: the browser runs in UTC
const by = { name: "Claude, laptop", level: "write", server: "the real server", at };
const states: [string, string, object][] = [
  ["plan", "I'll plan a public name for photos first.", { structuredContent: { ok: true, until: at + 900, by, plan: { words: ["route", "add", "photos"], changes: [
    { what: "DNS record", before: null, after: "the tunnel" }, { what: "Tunnel rule", before: null, after: "photos:2342" },
    { what: "Sign-in in front", before: null, after: "Only me" }, { what: "Uptime Kuma", before: null, after: "Photos monitor" }] } } }],
  ["status", "Here's how the server stands:", { structuredContent: { ok: true, command: "moi status", by, waits_for_you: ["route remove photos"], answer: { running: true, not_working: [],
    jobs: [...Array(11)].map((_, i) => ({ name: `check:c${i}`, last: { status: "up" } })).concat([{ name: "backup", last: { status: "ok", at: "2026-12-25T02:00:00Z" } }]) } } }],
  ["waiting", "Removing it needs your yes, so I've sent it to your phone.", { structuredContent: { ok: true, waiting: "a1", link: "https://moi.example.com/approve/a1", sent: ["ntfy"], command: "moi route remove photos", why: "it removes something", by: { ...by, at: at + 60 } } }],
  ["done", "You approved it, and it's done.", { structuredContent: { ok: true, state: "done", approved: true, command: "moi route remove photos", seconds: 2, by, changes: [
    { what: "Tunnel rule", before: "photos", after: null, undo: "`moi undo 7f3a`" }, { what: "DNS record", before: "photos.<domain>", after: null, undo: "`moi undo 91c2`" },
    { what: "Uptime Kuma", before: "Photos monitor", after: "paused", undo: "`moi undo 0b44`" }] } }],
  ["denied", "You said no, so photos stays.", { structuredContent: { ok: true, state: "denied", command: "moi route remove photos", reason: "Keep photos, I still share albums from it.", by } }],
  ["exec", "Checking the daemon on the test server:", { structuredContent: { ok: true, state: "done", kind: "exec", command: "systemctl status moi", exit: 0, seconds: 0, by: { ...by, server: "test server 1" },
    output: "● moi.service - moi daemon\n  Active: active (running) since 13:58\n  Memory: 21.4M" } }],
];

for (const theme of ["light", "dark"]) {
  test(`every widget the board draws, ${theme}`, async ({ page, context }) => {
    test.skip(test.info().project.name !== "computer", "the chat column is one size");
    const app = await signedIn(page, context, s);
    const chatPage = await context.newPage();
    await chatPage.emulateMedia({ colorScheme: theme as "light" | "dark", reducedMotion: "reduce" });
    for (const [name, said, result] of states) {
      await chat(chatPage, app, said, result, theme);
      await expect(inside(chatPage).locator(".w")).toBeVisible();
      await chatPage.waitForTimeout(700);
      shots.push(`widget-${name}-${theme}.png`);
      await expect(chatPage.locator("body > div")).toHaveScreenshot(`widget-${name}-${theme}.png`);
    }
  });
}
