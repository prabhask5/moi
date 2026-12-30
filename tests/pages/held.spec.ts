// What stays as it is while something else moves: a message, a choice, the place on a page, where the keyboard is.
// On the demo's invented server, at the size of each project. ARCHITECTURE.md § The app.
import { expect, test, type Page } from "@playwright/test";
import { open } from "./demo";
import { Server } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start("demo = true\n");
});
test.afterEach(() => s.stop());

/** The demo on a page, with nothing of its own over it. */
const at = async (page: Page, where: string, set = "() => {}", J = "{}") => {
  await open(page.context(), page, s, "/");
  await page.evaluate(
    `import(document.querySelector('script[type=module]').src.replace(/app\\.js$/, 'demo.js')).then(async (d) => {
      const h = (window.h = await d.stands({ ...${J}, at: ${JSON.stringify(where)}, set: ${set} }));
      sessionStorage.setItem("moi/demo:home", "1");
      return true;
    })`,
  );
  await page.locator(".view:last-of-type h1").first().waitFor();
};
const digits = async (page: Page) => {
  for (const d of "402711") await page.locator(`[data-pad="${d}"]`).last().dispatchEvent("pointerdown", { button: 0, bubbles: true });
};

test("a message can be read and pressed as long with Reduce Motion as without", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await at(page, "/");
  await page.locator('[data-do="link"]').last().click();
  const undo = page.locator(".say .do");
  await undo.waitFor();
  await page.waitForTimeout(2500);
  await expect(undo).toBeVisible();
});

test("the hours that were chosen are still chosen after Not yet, and then they count", async ({ page }) => {
  await at(page, "/approve/photos");
  await page.getByRole("button", { name: "4 h" }).click();
  await page.locator('[data-do="approve"]').click();
  await page.getByRole("button", { name: "Not yet" }).click();
  await expect(page.locator(".sheet")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "4 h" })).toHaveClass(/on/);
  await page.locator('[data-do="approve"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await digits(page);
  await expect(page.locator(".view:last-of-type")).toContainText("photos.example.com is gone", { timeout: 15_000 });
  await expect(page.locator("#stage, #rail").getByText(/writes · /).first()).toBeAttached();
});

test("what was approved is on every page that tells of it", async ({ page }) => {
  await at(page, "/approve/photos", "(W) => (W.mcp.windows = [])");
  await page.locator('[data-do="approve"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await digits(page);
  await expect(page.locator(".view:last-of-type")).toContainText("photos.example.com is gone", { timeout: 15_000 });
  const view = page.locator(".view:last-of-type");
  await page.evaluate("h.open('/server/logs')");
  await expect(view).toContainText("DNS record: photos.example.com → none");
  await page.evaluate("h.open('/apps/photos')");
  await expect(view).not.toContainText("photos.example.com");
  await page.evaluate("h.open('/')");
  await expect(view).toContainText("Uptime Kuma: Photos monitor → paused");
});

test("a message is never over a question of the page that came after it", async ({ page }) => {
  await at(page, "/settings/devices");
  await page.evaluate("h.open('/')");
  await page.locator('[data-do="link"]').last().click();
  await page.locator(".say .do").waitFor();
  await page.evaluate("document.querySelector('[data-go=\"/settings\"]').click()");
  await page.locator('[data-go="/settings/devices"]').last().click();
  await page.locator('[data-do="signout:all"]').click();
  await expect(page.locator(".sheet")).toBeVisible();
  await expect(page.locator(".say")).toBeHidden();
});

test("back is where it was left, by the browser and by the page's own way back", async ({ page }) => {
  await at(page, "/apps");
  const down = () => page.evaluate(() => [...document.querySelectorAll(".view .scroll")].at(-1)!.scrollTop);
  const card = page.locator('.view:last-of-type [data-go="/apps/code"]').first();
  const phone = test.info().project.name === "phone", backs = [() => page.goBack()] as (() => Promise<unknown>)[];
  if (phone) backs.push(() => page.locator(".back").last().click());
  else await page.setViewportSize({ width: 1000, height: 600 });
  for (const back of backs) {
    await card.scrollIntoViewIfNeeded();
    await page.waitForTimeout(200);
    const was = await down();
    expect(was).toBeGreaterThan(100);
    await card.locator("b").first().click();
    await expect(page.locator(".view:last-of-type h1")).toHaveText("Code");
    await page.waitForTimeout(500);
    await back();
    await expect(page.locator(".view:last-of-type h1")).toContainText("down");
    await expect.poll(async () => Math.abs((await down()) - was)).toBeLessThan(8);
    await page.waitForTimeout(500);
  }
});

test("by the keyboard: a question that is put away gives back its button, and the address copies", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-write", "clipboard-read"]).catch(() => {});
  await at(page, "/apps/media");
  const mute = page.locator('[data-do="mute"]').last();
  await mute.focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".sheet")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".sheet")).toHaveCount(0);
  await expect(mute).toBeFocused();
  await page.evaluate("h.open('/mcp-sessions')");
  const address = page.locator('[data-do="copy:address"]').last();
  await address.focus();
  await expect(address).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator(".say, .view:last-of-type")).toContainText([/[Cc]opied/]);
});

test("what doesn't run has no numbers of now", async ({ page }) => {
  await at(page, "/apps/media");
  const view = page.locator(".view:last-of-type");
  await page.waitForTimeout(2600);
  for (const n of await view.locator(".graph .num, .graph .n").allTextContents()) expect(n).toContain("–");
  await page.evaluate("h.open('/server/metrics')");
  await expect(view).toContainText("media is not running");
  await expect(view).not.toContainText("34 of 34");
});

test("Metrics says the same number of now for every range", async ({ page }) => {
  await at(page, "/server/metrics");
  const memory = async () => Number(await page.locator(".view:last-of-type .graph .num").first().evaluate((e) => [...e.querySelectorAll("i")].map((i) => i.querySelector("b:last-child")!.textContent).join("")));
  await page.waitForTimeout(2500);
  const first = await memory();
  expect(first).toBeGreaterThan(1);
  for (const r of ["1 h", "7 d", "30 d"]) {
    await page.getByRole("button", { name: r, exact: true }).click();
    await page.waitForTimeout(1500);
    expect(Math.abs((await memory()) - first), `${r}: ${await memory()}, ${first} for 24 h`).toBeLessThan(0.8);
  }
});

test("a small phone and one on its side show what a question is about, and every key", async ({ page }) => {
  test.skip(test.info().project.name !== "phone", "a phone's sizes");
  await at(page, "/approve/photos");
  for (const [width, height] of [[320, 568], [874, 402], [402, 874]]) {
    await page.setViewportSize({ width, height });
    await page.evaluate("h.open('/approve/photos')");
    await page.waitForTimeout(400);
    const foot = await page.locator(".view:last-of-type .acts").evaluate((e) => e.getBoundingClientRect().top);
    const change = await page.locator(".view:last-of-type").getByText("Tunnel rule").evaluate((e) => e.getBoundingClientRect().bottom);
    expect(change, `the first change at ${width} × ${height}`).toBeLessThan(foot);
    await page.locator('[data-do="approve"]').click();
    await page.locator('[data-pad="0"]').waitFor();
    await page.waitForTimeout(500);
    for (const what of ["Not yet", "Delete"]) expect(await page.getByRole("button", { name: what }).evaluate((e) => e.getBoundingClientRect().bottom), `${what} at ${width} × ${height}`).toBeLessThan(height);
    await page.getByRole("button", { name: "Not yet" }).click();
    await expect(page.locator(".sheet")).toHaveCount(0);
  }
});

test("Apps counts what is up, and says what is not", async ({ page }) => {
  const well = "W.needs = [], Object.assign(W.apps[0], { state: 'up', since: null })";
  await at(page, "/apps", `(W) => { ${well}; W.apps[4].state = "stopped"; }`);
  const view = page.locator(".view:last-of-type");
  await expect(view.locator("h1")).toHaveText("5 of 6 are up");
  await expect(view).toContainText("Radio is stopped. 2 updates are ready");
  await page.evaluate("h.change((W) => (W.apps[5].state = 'unwatched'))");
  await expect(view.locator("h1")).toHaveText("4 of 6 are up");
  await expect(view).toContainText("1 is stopped, 1 is not watched.");
  await page.evaluate("h.change((W, now) => Object.assign(W.apps[1], { state: 'down', since: now - 600, why: 'It answers 502.', muted_until: now + 3000 }))");
  await expect(view).toContainText("It answers 502 since 09:31. Muted for 50 min.");
});

test("a session that ends takes its question with it", async ({ page }) => {
  await at(page, "/mcp-sessions");
  const view = page.locator(".view:last-of-type");
  await page.locator('[data-do="end:grant"][data-on="laptop"]').click();
  await expect(page.locator('[data-do="end:grant"][data-on="laptop"]')).toHaveCount(0);
  await page.evaluate("h.open('/')");
  await expect(view).not.toContainText("Remove photos");
  await page.evaluate("h.open('/approve/photos')");
  await expect(view.locator('[data-do="approve"]')).toHaveCount(0);
});

test("a journey that is stopped before its first page leaves a page", async ({ page }) => {
  await open(page.context(), page, s, "/server");
  await page.locator(".demo-sign .lists").click();
  await page.locator('.demo-list [data-j="1"]').click();
  const stop = page.getByRole("button", { name: "Stop the journey" });
  await stop.waitFor();
  await page.waitForTimeout(900);
  await stop.dispatchEvent("click");
  await expect(page.locator("#stage > .view:last-of-type h1")).toBeVisible({ timeout: 10_000 });
  await expect(page.locator(".opening")).toHaveCount(0);
});
