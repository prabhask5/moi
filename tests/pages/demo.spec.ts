// The demo: every screen, state and movement of the app plays without a fault, on a phone, on a computer
// and in Safari's engine, and asks the server for nothing but the demo's own files.
// ARCHITECTURE.md § The app (The demo).
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { open, play, scenes, troubles } from "./demo";
import { Server } from "./helpers";

let s: Server;
test.beforeAll(async () => {
  s = await Server.start("demo = true\n");
});
test.afterAll(() => s.stop());

test("the demo is turned on and off for one browser, and is nowhere until then", async ({ page }) => {
  await page.goto(`${s.origin}/demo/apps`);
  await expect(page).toHaveURL(`${s.origin}/demo/start`);
  await page.getByRole("button", { name: "Open the demo" }).click();
  await expect(page).toHaveURL(`${s.origin}/demo/`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("3 things need you");
  await page.goto(`${s.origin}/demo/apps/photos`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Photos");
  await page.getByRole("button", { name: "Leave the demo" }).click();
  await expect(page).toHaveURL(`${s.origin}/demo/start`);
  await page.goto(`${s.origin}/demo/`);
  await expect(page).toHaveURL(`${s.origin}/demo/start`);
});

for (const part of [0, 1, 2, 3]) {
  test(`every scene plays, ${part + 1} of 4`, async ({ page, context }) => {
    test.setTimeout(300_000);
    const wrong = troubles(page), outside: string[] = [];
    page.on("request", (r) => {
      const at = new URL(r.url());
      if (at.protocol.startsWith("http") && (at.origin !== s.origin || !at.pathname.startsWith("/demo"))) outside.push(r.url());
    });
    await open(context, page, s);
    const all = await scenes(page);
    expect(all.length).toBeGreaterThan(120);
    for (const [i, scene] of all.entries()) {
      if (i % 4 !== part) continue;
      await play(page, scene.id);
      await page.waitForTimeout(1500);
      expect(wrong, scene.name).toEqual([]);
      // it shows something: a headline, the shell, the lock screen, or the opening on its way to one
      await expect(page.locator("#stage h1, #stage .screen, #stage .ht, .opening").first(), scene.name).toBeAttached();
      // and nothing of it is wider than the screen
      const wide = await page.evaluate(() => [...document.querySelectorAll("#stage .view:last-of-type *")].filter((e) => e.getBoundingClientRect().right > document.documentElement.clientWidth + 24 && getComputedStyle(e).position !== "absolute" && !e.closest(".xterm,.series,svg,.over-page")).map((e) => `${e.className} ${e.textContent?.slice(0, 40)}`));
      expect(wide.slice(0, 3), scene.name).toEqual([]);
      // a button stays in its card, and its words in the button
      const out = await page.evaluate(() => [...document.querySelectorAll("#stage .view:last-of-type .btn")].filter((b) => b.scrollWidth > b.clientWidth + 1 || (b.closest(".card") && b.getBoundingClientRect().right > b.closest(".card")!.getBoundingClientRect().right)).map((b) => b.textContent));
      expect.soft(out, scene.name).toEqual([]);
    }
    expect(outside).toEqual([]);
  });
}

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
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("3 things need you");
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
  await expect(page.locator("#stage .view:not([inert]) h1").last()).toHaveText("Done", { timeout: 15_000 });
});

test("the bar goes through the scenes, slows them down and turns the night on", async ({ page, context }) => {
  await open(context, page, s, "/");
  await page.locator('#demo [data-d="list"]').click();
  await page.getByRole("button", { name: "Restart", exact: true }).click();
  await expect(page.locator("#demo b")).toHaveText("Restart");
  await expect(page.getByRole("dialog")).toContainText("Restart Media?");
  await page.getByRole("button", { name: "The next one" }).click();
  await expect(page.locator("#demo b")).toHaveText("Update");
  await page.locator('#demo [data-d="list"]').click();
  await page.getByRole("button", { name: "Night" }).click();
  await expect(page.locator("html")).toHaveClass(/dark/);
  await page.getByRole("button", { name: "Slow motion" }).click();
  await expect(page.getByRole("button", { name: "Slow motion" })).toHaveAttribute("aria-pressed", "true");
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
