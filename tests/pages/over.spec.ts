// The demo is the live app: its pages are the app's to the pixel, what it adds lies over them and folds into
// one dot, and it is as light or dark as whoever looks has it. ARCHITECTURE.md § The app (The demo).
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { play, scenes } from "./demo";
import { Server } from "./helpers";

let s: Server;
test.beforeAll(async () => {
  s = await Server.start("demo = true\n");
});
test.afterAll(() => s.stop());

const WEB = join(__dirname, "../../src/web");
/** Every page of the app that has an address. */
const PAGES = ["/", "/apps", "/apps/photos", "/apps/media", "/server", "/server/metrics", "/server/backups", "/server/logs", "/server/secrets", "/server/secrets/github", "/server/adguard", "/server/devbox", "/mcp-sessions", "/mcp-sessions/laptop/writes", "/mcp-sessions/laptop/root", "/approve/photos", "/approve/older", "/settings", "/settings/passcode", "/settings/passcode/new", "/settings/devices", "/settings/tokens", "/settings/notifications", "/settings/links", "/settings/about", "/terminal", "/signin", "/nowhere"];
const SIGN = ".demo-sign", DOT = "Open the demo's sign";
const kinds = () => (test.info().project.name === "computer" ? ["a computer"] : ["Safari", "the Home Screen"]);
/** An app on the Home Screen says that it stands alone. */
const alone = async (page: Page) => {
  await page.addInitScript(() => Object.defineProperty(navigator, "standalone", { value: true }));
};
const still = (page: Page) =>
  page.waitForFunction(() => document.querySelector("#stage .view h1, #stage .view .digits, #stage .screen, .over-page") && !document.querySelector(".opening, .way") && !document.getAnimations().some((a) => a.playState === "running" && a.effect?.getComputedTiming().endTime !== Infinity && !(a.effect as KeyframeEffect).target?.closest(".waits, .num, .coming")), undefined, { timeout: 15_000 }).catch(async () => {
    throw new Error(`${page.url()} does not come to rest: ${await page.evaluate(() => document.querySelector("#stage .view h1")?.textContent + " " + document.getAnimations().filter((a) => a.playState === "running").map((a) => (a.effect as KeyframeEffect).target?.outerHTML.slice(0, 90)).join(" | "))}`);
  });
/** The place, size, text size and inner distances of everything of the app's. */
const all = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll("#stage, #stage *, #rail, #rail *")].filter((e) => !e.closest(".xterm, .num, svg")).map((e) => {
      const r = e.getBoundingClientRect(), c = getComputedStyle(e);
      return `${e.tagName.toLowerCase()}.${(e.getAttribute("class") || "").trim()} ${[r.x, r.y, r.width, r.height].map((n) => n.toFixed(1)).join(" ")} ${c.fontSize} ${c.padding} ${c.margin} ${c.display} ${c.visibility}`;
    }),
  );
/** What it says, without what goes on by the second. */
const text = (page: Page) => page.evaluate(() => (document.querySelector("#rail") as HTMLElement).innerText + (document.querySelector("#stage") as HTMLElement).innerText.replace(/\d+/g, "#"));

for (const kind of [0, 1]) {
  test(`a page of the demo is the live page, element by element (${kind})`, async ({ browser }, info) => {
    test.skip(!kinds()[kind], "a computer has one kind of window");
    test.setTimeout(600_000);
    const use = info.project.use, context = await browser.newContext({ viewport: use.viewport, userAgent: use.userAgent, isMobile: use.isMobile, hasTouch: use.hasTouch, deviceScaleFactor: 1, reducedMotion: "reduce", serviceWorkers: "block", timezoneId: "UTC" });
    const [live, demo] = [await context.newPage(), await context.newPage()];
    // the app as it is served to whoever is signed in, with the demo's server in the place of the real one
    await live.route(/\/server\.js$/, async (r) => r.fulfill({ contentType: "text/javascript", body: readFileSync(join(WEB, "demo.js"), "utf8").replace("export const begun = async () => {", "export const begun = async () => { await styled; return ready();") }));
    for (const page of [live, demo]) if (kinds()[kind] === "the Home Screen") await alone(page);
    for (const at of PAGES) {
      await live.goto(`${s.origin}${at}`);
      await demo.goto(`${s.origin}/demo${at === "/" ? "" : at}`);
      await still(live);
      await still(demo);
      await expect(demo.locator(SIGN), at).toHaveCount(1);
      await expect(live.locator(SIGN), at).toHaveCount(0);
      const [a, b] = [await text(live), await text(demo)];
      expect(b, `${at}: its words`).toBe(a);
      expect(await demo.title(), at).toBe(await live.title());
      await expect.poll(async () => { const [l, d] = [await all(live), await all(demo)]; return d.filter((x, i) => x !== l[i]).slice(0, 4).concat(l.length === d.length ? [] : [`${l.length} and ${d.length} elements`]); }, { message: at, timeout: 8000 }).toEqual([]);
      // and with all of the demo's own taken away, what is left stands where it stood
      const before = await all(demo);
      await demo.evaluate(() => document.querySelectorAll("[data-over], link[href*='demo.css']").forEach((e) => e.remove()));
      expect((await all(demo)).filter((x, i) => x !== before[i]), `${at}, without the demo's own`).toEqual([]);
    }
    await context.close();
  });
}

test("the app's own style and scripts know nothing of the demo", () => {
  const words = /demo|journey|\bplays\b|data-over/i, bare = (f: string) => readFileSync(join(WEB, f), "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  expect(bare("style.css")).not.toMatch(words);
  for (const f of ["pages.js", "parts.js", "moves.js", "graph.js", "dots.js", "asking.js", "gate.js", "passcode.js", "messages.js", "terminal.js", "opening.js", "patch.js", "way.js"]) expect(bare(f), f).not.toMatch(/demo|journey/i);
  // the app knows its address and where its data comes from; Settings has the row that leads there
  expect(bare("app.js").split("\n").filter((l) => /demo/i.test(l)).map((l) => l.trim())).toEqual([
    'export const BASE = location.pathname === "/demo" || location.pathname.startsWith("/demo/") ? "/demo" : "";',
    "demo: () => source.demo(),",
    expect.stringMatching(/^const OWN = /),
    'source = await (BASE ? import("./demo.js") : import("./server.js"));',
  ]);
  expect(bare("settings.js").match(/demo/gi)?.length).toBe(4);
});

/** What can be read or touched under the dot and where it is touched. */
const under = (page: Page) =>
  page.evaluate(() => {
    const spot = document.querySelector(".demo-sign:not(.tells-code) .spot, .journey .ring")?.getBoundingClientRect() ?? new DOMRect(-9, -9, 0, 0), hit: string[] = [];
    const meets = (r: DOMRect) => r.width > 0 && r.height > 0 && r.right > spot.left + 0.5 && r.left < spot.right && r.bottom > spot.top && r.top < spot.bottom;
    const seen = (e: Element) => !e.closest("[data-over], [inert], .lockprint") && getComputedStyle(e).visibility !== "hidden";
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      if (!n.textContent!.trim() || !seen(n.parentElement!) || n.parentElement!.closest(".off-page, script, noscript, .xterm-helpers, .xterm-accessibility")) continue;
      const r = document.createRange();
      r.selectNodeContents(n);
      if ([...r.getClientRects()].some(meets)) hit.push(`text: ${n.textContent!.trim().slice(0, 40)}`);
    }
    for (const e of document.querySelectorAll("button, a, input, textarea, select, [data-go], [data-do]")) if (seen(e) && [...e.getClientRects()].some(meets)) hit.push(`touch: ${e.outerHTML.slice(0, 80)}`);
    return hit;
  });

test("nothing that is read or touched is under the dot, on any page, however far it is scrolled", async ({ page }) => {
  test.setTimeout(400_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => sessionStorage.setItem("moi/demo:dot", "1"));
  for (const at of PAGES) {
    await page.goto(`${s.origin}/demo${at}`);
    await still(page);
    // Terminal, and choosing another passcode, ask for the one there is: there is no dot until it is typed
    if (await page.locator(`${SIGN}.tells-code`).count()) {
      for (const d of "402711") await page.locator(`[data-pad="${d}"]`).last().click();
      await expect(page.locator(`${SIGN}.tells-code`)).toHaveCount(0);
      await page.waitForTimeout(900);
      if (at === "/terminal") await page.evaluate(() => dispatchEvent(new CustomEvent("moi:types", { detail: "docker ps\rls -la /opt/apps/photos/library/2026/december/a-long-name-that-goes-to-the-edge\r" })));
      await page.waitForTimeout(900);
    }
    const far = await page.evaluate(() => [...document.querySelectorAll("#stage .view .scroll")].at(-1)?.scrollHeight ?? 0);
    for (let y = 0; y <= far; y += 60) {
      await page.evaluate((to) => [...document.querySelectorAll("#stage .view .scroll")].at(-1)?.scrollTo(0, to), y);
      expect(await under(page), `${at}, at ${y}`).toEqual([]);
    }
  }
  // and in every state that a test knows
  for (const scene of await scenes(page)) {
    await play(page, scene.id);
    await page.waitForTimeout(120);
    if (await page.locator(".demo-sign .spot").count()) expect(await under(page), scene.name).toEqual([]);
  }
});

const pill = (page: Page) => page.locator(`${SIGN} .pill`).evaluate((e) => ((r) => [Math.round(innerWidth - r.right), Math.round(r.height), Math.round(((r.top + r.bottom) / 2 / innerHeight) * 1000) / 10])(e.getBoundingClientRect()));

test("the sign grows out of the dot, folds at the first touch, stays a dot, and comes back out of it", async ({ page }) => {
  const wide = test.info().project.name === "computer";
  await page.addInitScript(() => sessionStorage.setItem("moi/demo:open", "1"));
  await page.goto(`${s.origin}/demo`);
  const sign = page.locator(SIGN), dot = page.getByRole("button", { name: DOT });
  await expect(sign).not.toHaveClass(/folded/);
  await expect.poll(() => pill(page)).toEqual([8, 44, 42]);
  // a touch on the page folds it, and does there what it was meant to do
  await page.locator('[data-go="/apps"]').last().click();
  await expect(page.locator("#stage .view").last().getByRole("heading", { level: 1 })).toHaveText(/up|down/);
  await expect(sign).toHaveClass(/folded/);
  const at = await dot.evaluate((e) => ((r) => [innerWidth - r.right, r.width, r.height])(e.getBoundingClientRect()));
  expect(at).toEqual([0, wide ? 24 : 20, 72]);
  // it stays one on the next page, and after a reload
  await page.locator('[data-go="/server"]').last().click();
  await page.waitForTimeout(500);
  await expect(sign).toHaveClass(/folded/);
  await page.reload();
  await expect(page.locator("html.ready")).toBeAttached();
  await expect(sign).toHaveClass(/folded/);
  await dot.click();
  await expect(sign).not.toHaveClass(/folded/);
  // its own button, Escape and a letter fold it too
  await page.getByRole("button", { name: "Collapse" }).click();
  await expect(sign).toHaveClass(/folded/);
  for (const key of ["Escape", "a"]) {
    await dot.click();
    await expect(sign).not.toHaveClass(/folded/);
    await page.keyboard.press(key);
    await expect(sign).toHaveClass(/folded/);
  }
  // the row in Settings is the live one, and opens the sign
  await page.goto(`${s.origin}/demo/settings`);
  await page.locator('[data-do="demo"]').click();
  await expect(sign).not.toHaveClass(/folded/);
  expect(new URL(page.url()).pathname).toBe("/demo/settings");
  // the list is a page with a Close of its own, and closes to the dot
  await page.getByRole("button", { name: "Journeys" }).click();
  const list = page.locator(".demo-list"), stage = await page.locator("#stage").boundingBox();
  await expect.poll(async () => await list.boundingBox()).toEqual(stage);
  await page.getByRole("button", { name: "Close" }).click();
  await expect(list).toHaveCount(0);
  await expect(sign).toHaveClass(/folded/);
});

test("where the demo asks for a passcode the sign says it, until it is typed", async ({ page }) => {
  await page.addInitScript(() => sessionStorage.setItem("moi/demo:open", "1"));
  await page.goto(`${s.origin}/demo/terminal`);
  const sign = page.locator(SIGN);
  await expect(sign.locator(".code")).toHaveText("Passcode 402711");
  await expect.poll(() => sign.evaluate((e) => e.getBoundingClientRect().top)).toBeLessThan(60);
  for (const d of "402711") await page.locator(`[data-pad="${d}"]`).last().click();
  await expect(page.locator("[data-pad]")).toHaveCount(0);
  await expect(sign.locator(".code")).toBeHidden();
  // where one is chosen there is none to say, but the one before it
  await page.goto(`${s.origin}/demo/settings/passcode/new`);
  await expect(sign.locator(".code")).toHaveText("Passcode 402711");
  for (const d of "402711") await page.locator(`[data-pad="${d}"]`).last().click();
  await expect(page.getByRole("heading", { name: "The new one" })).toBeVisible();
  await expect(sign.locator(".code")).toBeHidden();
});

test("the bar folds into the same dot, with the line as a thin ring in it, and stays folded", async ({ page }) => {
  await page.goto(`${s.origin}/demo/server`);
  await expect(page.locator("html.ready")).toBeAttached();
  const rect = (what: string) => page.locator(what).evaluate((e) => ((r) => [r.x, r.y, r.width, r.height].map((n) => Math.round(n * 2) / 2))(e.getBoundingClientRect()));
  const width = page.viewportSize()!.width, height = page.viewportSize()!.height, size = width < 900 ? 15 : 20;
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "player.js")).then((m) => void m.player.start(1))`);
  await page.getByRole("region", { name: "The journey" }).getByRole("button", { name: "Collapse" }).click();
  await expect.poll(() => rect(".journey .box")).toEqual([width - 2 - size, Math.round((height * 0.42 - size / 2) * 2) / 2, size, size]);
  const ring = await page.locator(".journey g").evaluate((e) => ((r) => r.width)(e.getBoundingClientRect()));
  expect(ring).toBeLessThan(size);
  expect(ring).toBeGreaterThan(size / 2);
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "player.js")).then((m) => void m.player.start(2))`);
  await page.waitForTimeout(1200);
  await expect.poll(() => rect(".journey .box")).toEqual([width - 2 - size, Math.round((height * 0.42 - size / 2) * 2) / 2, size, size]);
  await page.getByRole("button", { name: "Open the bar" }).click();
  await expect.poll(async () => (await rect(".journey .box"))[3]).toBe(108);
});

const DARK = "rgb(23, 24, 31)";
/** Every colour that the page has had, frame by frame, from the first on. */
const watches = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as { colours: Set<string> };
    w.colours = new Set();
    const look = () => {
      if (document.body) for (const e of [document.body, ...document.querySelectorAll(".view, .jump, .demo-list")]) w.colours.add(getComputedStyle(e).backgroundColor);
      requestAnimationFrame(look);
    };
    look();
  });
const colours = async (page: Page) => (await page.evaluate(() => [...(window as unknown as { colours: Set<string> }).colours])).filter((c) => c !== "rgba(0, 0, 0, 0)");
for (const how of ["as the device is", "as it was chosen in the live app"]) {
  test(`in the dark there is no light frame, ${how}`, async ({ page }) => {
    test.setTimeout(120_000);
    const chosen = how.startsWith("as it was");
    await page.emulateMedia({ colorScheme: chosen ? "light" : "dark" });
    await watches(page);
    if (chosen) await page.addInitScript(() => localStorage.setItem("moi:night", "on"));
    await page.addInitScript(() => sessionStorage.setItem("moi/demo:open", "1"));
    await page.goto(`${s.origin}/demo`);
    await expect(page.locator(SIGN)).toBeVisible();
    await page.getByRole("button", { name: "Journeys" }).click();
    await page.waitForTimeout(400);
    await page.getByRole("button", { name: /A quiet day/ }).click();
    await expect(page.locator(".jump")).toHaveCount(0, { timeout: 30_000 });
    await page.waitForTimeout(1500);
    await page.getByRole("button", { name: "Stop the journey" }).click();
    await page.waitForTimeout(400);
    await page.reload();
    await expect(page.locator("html.ready")).toBeAttached();
    expect(await colours(page)).toEqual([DARK]);
  });
}

test("a step that shows Night goes there and comes back, and what is chosen in the demo stays in it", async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ colorScheme: "dark" });
  await page.addInitScript(() => sessionStorage.setItem("moi/demo:open", "1"));
  await page.goto(`${s.origin}/demo/settings`);
  await expect(page.locator("html.ready")).toBeAttached();
  const colour = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  // chosen by hand: it holds on the next page, and the live app has not heard of it
  await page.locator('[data-do="night"]').click();
  await expect.poll(colour).not.toBe(DARK);
  await page.reload();
  await expect.poll(colour).not.toBe(DARK);
  expect(await page.evaluate(() => localStorage.getItem("moi:night"))).toBeNull();
  await page.locator('[data-do="night"]').click();
  await expect.poll(colour).toBe(DARK);
  // in a journey, stopped in the middle of it: whoever watches has their own again
  await watches(page);
  await page.reload();
  await expect(page.locator("html.ready")).toBeAttached();
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "player.js")).then(async (m) => {
    const all = await import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "journeys.js"));
    m.player.start(all.JOURNEYS.findIndex((j) => j.name === "Settings"));
  })`);
  await expect.poll(colour, { timeout: 40_000 }).not.toBe(DARK);
  await page.getByRole("button", { name: "Stop the journey" }).click();
  await expect.poll(colour).toBe(DARK);
});

test("on the Home Screen nothing of the demo is in the strip behind the clock", async ({ page }) => {
  test.skip(test.info().project.name !== "phone", "an iPhone's");
  await alone(page);
  await page.goto(`${s.origin}/demo/terminal`);
  await expect(page.locator(`${SIGN} .code`)).toBeVisible();
  await expect.poll(() => page.locator(`${SIGN} .pill`).evaluate((e) => e.getBoundingClientRect().top)).toBe(40);
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "player.js")).then((m) => void m.player.start(1))`);
  await expect.poll(() => page.locator(".journey .box").evaluate((e) => Math.round(e.getBoundingClientRect().top))).toBe(40);
});

test("with Reduce Motion the sign changes at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto(`${s.origin}/demo/server`);
  await expect(page.locator("html.ready")).toBeAttached();
  await page.getByRole("button", { name: "Collapse" }).click();
  expect(await page.locator(`${SIGN} .pill`).evaluate((e) => e.getAnimations({ subtree: true }).length)).toBe(0);
});
