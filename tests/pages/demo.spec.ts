// The demo: every screen, state and movement of the app plays without a fault, on a phone, on a computer
// and in Safari's engine, and asks the server for nothing but the demo's own files.
// ARCHITECTURE.md § The app (The demo).
import { readFileSync } from "node:fs";
import { expect, type Page, test } from "@playwright/test";
import { open, play, scenes, troubles } from "./demo";
import { Server } from "./helpers";

let s: Server;
test.beforeAll(async () => {
  s = await Server.start("demo = true\n");
});
test.afterAll(() => s.stop());

test("the demo is there for anybody at its own address, and says that it is one", async ({ page }) => {
  await page.goto(`${s.origin}/demo`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("3 things need you");
  await expect(page).toHaveTitle("moi");
  await expect(page.locator(".demo-sign .pill")).toBeVisible();
  // an iPhone keeps the first colour of what is fixed at the page's top behind its clock
  expect(await page.evaluate(() => [...document.querySelectorAll("body, body *")].filter((e) => getComputedStyle(e).position === "fixed" && !e.classList.contains("off-page")).map((e) => e.tagName + e.className))).toEqual([]);
  await page.goto(`${s.origin}/demo/apps/photos`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Photos");
});

/** What of a journey's player the tests use. */
type Player = { player: { start: (j: number, part?: number) => void; now: () => { journey: number; moment: number; held: boolean; going: boolean } | null; part: () => number; parts: () => unknown[]; far: () => number }; speed: (to: number) => void; told: { missed: string[]; jumps: { ms: number }[]; over: number; looks: unknown } };
const player = async (page: Page) => {
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "player.js")).then((m) => { window.demo = m; })`);
};
type Demo = { demo: Player };

for (let part = 0; part < 4; part++) {
  test(`every journey plays to its end, ${part + 1} of 4`, async ({ page, context }) => {
    test.setTimeout(600_000);
    const wrong = troubles(page), outside: string[] = [];
    page.on("request", (r) => {
      const at = new URL(r.url());
      if (at.protocol.startsWith("http") && (at.origin !== s.origin || !at.pathname.startsWith("/demo"))) outside.push(r.url());
    });
    await open(context, page, s, "/");
    await player(page);
    // at the end of each moment everything stands still, and the page is looked at
    const all = await page.evaluate(() => {
      const w = window as unknown as Demo & { seen: string[] };
      w.seen = [];
      w.demo.speed(4);
      w.demo.told.looks = (name: string, i: number) => {
        const view = [...document.querySelectorAll("#stage .view")].at(-1), width = document.documentElement.clientWidth;
        if (!document.querySelector("#stage h1, #stage .screen, #stage .ht, .gate-pad, .lockscreen, .way")) w.seen.push(`${name}, ${i}: nothing is there`);
        for (const e of view?.querySelectorAll("*") ?? []) {
          const r = e.getBoundingClientRect();
          if (r.right > width + 24 && r.width > 0 && !e.closest(".xterm, .keys, .series, svg, .tabs") && getComputedStyle(e).position !== "fixed") w.seen.push(`${name}, ${i}: wider than the screen: ${e.className}`);
          if (e.matches(".btn") && (e.scrollWidth > e.clientWidth + 1 || (e.closest(".card") && r.right > e.closest(".card")!.getBoundingClientRect().right))) w.seen.push(`${name}, ${i}: out of its button: ${e.textContent}`);
        }
      };
      return document.querySelectorAll(".demo-sign").length;
    });
    expect(all).toBe(1);
    const n = await page.evaluate(() => import(document.querySelector<HTMLScriptElement>("script[type=module]")!.src.replace(/app\.js$/, "journeys.js")).then((m) => m.JOURNEYS.length));
    expect(n).toBeGreaterThan(5);
    for (let j = part; j < n; j += 4) {
      await page.evaluate((i) => void (window as unknown as Demo).demo.player.start(i), j);
      await expect.poll(() => page.evaluate((i) => (window as unknown as Demo).demo.told.over > 0 || (window as unknown as Demo).demo.player.now()?.journey !== i, j), { timeout: 240_000, intervals: [500] }).toBe(true);
      expect(await page.evaluate(() => (window as unknown as Demo & { seen: string[] }).demo.told.missed.concat((window as unknown as { seen: string[] }).seen))).toEqual([]);
      // (one shows a page that breaks: that one says why in the console)
      expect(wrong.filter((w) => !/dayWords|hours\.filter/.test(w))).toEqual([]);
      await page.evaluate(() => ((window as unknown as Demo).demo.told.over = 0));
    }
    expect(outside).toEqual([]);
  });
}

test("the bar: the line, back as a music player has it, a touch that holds, the circle, and Stop", async ({ page, context }) => {
  test.setTimeout(180_000);
  await open(context, page, s, "/");
  await player(page);
  const now = () => page.evaluate(() => ((d) => ({ ...d.player.now(), part: d.player.now() && d.player.part(), far: d.player.far() }))((window as unknown as Demo).demo));
  const there = () => expect.poll(async () => (await now()).going, { timeout: 20_000 }).toBe(false);
  const key = (name: string) => page.getByRole("region", { name: "The journey" }).getByRole("button", { name, exact: true });
  await page.getByRole("button", { name: "Journeys" }).click();
  await page.getByRole("button", { name: /A quiet day/ }).click();
  // a journey begins under a card with its name, and says which one it is
  await expect(page.locator(".jump")).toContainText("A quiet day");
  await expect(page.locator(".jump")).toContainText(/2 of \d+/);
  await expect(page.locator(".demo-sign")).toHaveCount(0);
  await there();
  const box = (what: string) => page.locator(what).evaluate((e) => ((r) => [Math.round(r.width), Math.round(r.height)])(e.getBoundingClientRect()));
  expect(await box(".journey .box")).toEqual([test.info().project.name === "computer" ? 420 : Math.min(386, page.viewportSize()!.width - 12), 108]);
  await expect(key("The part before")).toBeDisabled();
  await expect(key("The journey before")).toBeEnabled();
  // the next part, and back at once to the one before; later back is this one's beginning
  await key("The next part").click();
  await there();
  expect((await now()).part).toBe(1);
  await expect(key("The part before")).toBeEnabled();
  await key("The part before").click();
  await there();
  expect((await now()).part).toBe(0);
  await key("The next part").click();
  await there();
  await page.waitForTimeout(3300);
  await key("The part before").click();
  await there();
  expect((await now()).part).toBe(1);
  // a touch on the page, and nothing moves; another, and it goes on
  await page.locator(".pane").click({ position: { x: 60, y: 500 } });
  await expect(page.getByText("Touch to go on")).toBeVisible();
  await expect(key("Go on")).toBeVisible();
  const held = (await now()).far;
  await page.waitForTimeout(1200);
  expect((await now()).far).toBe(held);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await now()).far).toBeGreaterThan(held);
  // the line: dragged, it names the part under the finger, and goes there when it is let go
  const line = (await page.locator(".journey .along").boundingBox())!;
  await page.mouse.move(line.x + 30, line.y + 10);
  await page.mouse.down();
  await page.mouse.move(line.x + line.width - 12, line.y + 10, { steps: 6 });
  await expect(page.locator(".journey p")).toHaveText("A link for a chat");
  await page.mouse.up();
  await there();
  const last = await page.evaluate(() => (window as unknown as Demo).demo.player.parts().length - 1);
  expect((await now()).part).toBe(last);
  await expect(key("The next part")).toBeDisabled();
  // the dot in the page's margin, and out of it again
  const dot = test.info().project.name === "computer" ? 20 : 15;
  await key("Collapse").click();
  await expect.poll(() => box(".journey .box")).toEqual([dot, dot]);
  await page.getByRole("button", { name: "Open the bar" }).click();
  await expect.poll(async () => (await box(".journey .box"))[1]).toBe(108);
  // Stop leaves one where one is, in a demo that can be used
  await key("Stop the journey").click();
  await expect(page.locator(".journey, .pane, .hand")).toHaveCount(0);
  await page.locator('[data-go="/apps"]').last().click();
  await expect(page.locator("#stage .view").last().getByRole("heading", { level: 1 })).toHaveText("All 6 are up");
  // the touch on the page folded the sign
  await page.getByRole("button", { name: "Open the demo's sign" }).click();
  await page.getByRole("button", { name: "Journeys" }).click();
  await expect(page.getByRole("button", { name: "Go on with 2, A quiet day" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".demo-list")).toHaveCount(0);
  await page.getByRole("button", { name: "Open the demo's sign" }).click();
  await page.getByRole("button", { name: "Exit" }).click();
  await expect(page).toHaveURL(`${s.origin}/`);
});

test("with Reduce Motion the bar changes its form at once, and the journeys still play", async ({ page, context }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(context, page, s, "/");
  await player(page);
  await page.evaluate(() => void (window as unknown as Demo).demo.player.start(1));
  await expect.poll(() => page.evaluate(() => (window as unknown as Demo).demo.player.now()?.going), { timeout: 20_000 }).toBe(false);
  await page.getByRole("button", { name: "Collapse" }).click();
  await page.waitForTimeout(120);
  expect(await page.locator(".journey .box").evaluate((e) => Math.round(e.getBoundingClientRect().width))).toBe(test.info().project.name === "computer" ? 20 : 15);
  await expect.poll(() => page.evaluate(() => (window as unknown as Demo).demo.player.now()!.moment), { timeout: 30_000 }).toBeGreaterThan(1);
});

test("with Reduce Motion everything is simply there", async ({ page, context }) => {
  test.setTimeout(240_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  const wrong = troubles(page);
  await open(context, page, s);
  for (const scene of (await scenes(page)).filter((_, i) => i % 5 === 0)) {
    await play(page, scene.id);
    await page.waitForTimeout(500);
    expect(wrong, scene.name).toEqual([]);
    const moving = await page.evaluate(() => document.getAnimations().filter((a) => a.playState === "running").map((a) => (a.effect as KeyframeEffect).target as Element).filter((e) => document.contains(e)).map((e) => e.outerHTML.slice(0, 200)));
    expect(moving, scene.name).toEqual([]);
  }
});

test("in large text every scene keeps its words on the screen and in their buttons", async ({ page, context }) => {
  test.setTimeout(300_000);
  test.skip(test.info().project.name === "safari");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(context, page, s);
  await page.evaluate(() => (document.documentElement.style.setProperty("--t", "1.5px"), document.documentElement.classList.add("big")));
  for (const scene of await scenes(page)) {
    await play(page, scene.id);
    await page.waitForTimeout(350);
    const out = await page.evaluate(() => {
      const width = document.documentElement.clientWidth, view = [...document.querySelectorAll("#stage .view")].at(-1)!;
      return [...view.querySelectorAll<HTMLElement>("h1, h2, b, p, span, button")].filter((e) => {
        const r = e.getBoundingClientRect();
        return r.width > 0 && !e.closest(".xterm, .keys, .series, svg, .over-page") && (r.right > width + 1 || (e.matches(".btn") && e.scrollWidth > e.clientWidth + 1));
      }).map((e) => `${e.className} ${e.textContent!.slice(0, 40)}`).slice(0, 4);
    });
    expect.soft(out, scene.name).toEqual([]);
  }
});

test("the work of a frame fits in the frame, where the most moves", async ({ page, context }) => {
  test.setTimeout(120_000);
  test.skip(test.info().project.name !== "phone");
  await open(context, page, s);
  await page.evaluate(() => {
    const w = window as unknown as { per: Map<number, number> }, real = requestAnimationFrame.bind(window);
    w.per = new Map();
    window.requestAnimationFrame = (f) => real((n) => {
      const began = performance.now();
      f(n);
      w.per.set(n, (w.per.get(n) || 0) + performance.now() - began);
    });
  });
  for (const id of ["home", "apps-restart", "app", "ask-yes"]) {
    // the best of three: other tests run on the same machine
    let best = Infinity;
    for (let i = 0; i < 3 && best > 16.7; i++) {
      await page.evaluate(() => (window as unknown as { per: Map<number, number> }).per.clear());
      await play(page, id);
      await page.waitForTimeout(2500);
      const took = await page.evaluate(() => [...(window as unknown as { per: Map<number, number> }).per.values()].sort((a, b) => b - a));
      best = Math.min(best, took[Math.floor(took.length / 20)]);
    }
    expect.soft(best, `${id}: 19 of 20 frames, in ms`).toBeLessThan(16.7);
  }
});

test("a screen reader finds a name and a role for everything, in every scene", async ({ page, context }) => {
  test.setTimeout(300_000);
  test.skip(test.info().project.name === "safari");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(context, page, s);
  await page.evaluate(readFileSync(require.resolve("axe-core/axe.min.js"), "utf8"));
  for (const scene of await scenes(page)) {
    await play(page, scene.id);
    await page.waitForTimeout(350);
    // the inks of good and bad are the design's own, with a word and a shape beside each; a device that asks
    // for more contrast gets darker ones
    const wrong = await page.evaluate(async () => {
      const { axe } = window as unknown as { axe: { run: (at: object, how: object) => Promise<{ violations: { id: string; nodes: { html: string }[] }[] }> } };
      const seen = await axe.run({ include: [["#stage"], ["#rail"]] }, { resultTypes: ["violations"], rules: { region: { enabled: false }, "color-contrast": { enabled: false } } });
      return seen.violations.map((v) => `${v.id}: ${v.nodes[0].html.slice(0, 120)}`);
    });
    expect.soft(wrong, scene.name).toEqual([]);
  }
});

test("the keyboard alone opens what waits and answers it", async ({ page, context }) => {
  test.skip(test.info().project.name !== "computer");
  await open(context, page, s, "/");
  await play(page, "home");
  await expect(page.locator("#stage .view").last().getByRole("heading", { level: 1 })).toHaveText("3 things need you");
  await expect(page.locator("#stage .view")).toHaveCount(1);
  const to = async (words: string) => {
    for (let i = 0; i < 60; i++) {
      await page.keyboard.press("Tab");
      const at = await page.evaluate(() => document.activeElement?.closest("#stage") && document.activeElement.textContent);
      if (at?.startsWith(words)) return page.keyboard.press("Enter");
    }
    throw new Error(`Tab does not come to ${words}`);
  };
  await to("See");
  await expect(page.locator("#stage .view:not([inert]) h1").last()).toHaveText("Remove the name photos.example.com?");
  await page.waitForTimeout(700);
  await to("Approve");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.type("402711");
  await expect(page.locator("#stage .view:not([inert]) h1").last()).toHaveText("Done", { timeout: 15_000 });
});

test("an app is restarted by hand, from the card to the note in Logs", async ({ page, context }) => {
  await open(context, page, s, "/apps");
  await page.locator('[data-k="app-media"]').getByRole("button", { name: "Restart" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Restart" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("All 6 are up", { timeout: 15_000 });
  await page.getByRole("button", { name: "Server", exact: true }).click();
  await page.locator('[data-k="hub-logs"]').click();
  await expect(page.locator(".view").last()).toContainText("Media restarted");
});
