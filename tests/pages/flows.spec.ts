// What a person and an app do with moi's pages, end to end, with a real passkey ceremony.
import { expect, test } from "@playwright/test";
import { App, Server, passkey, signedIn, waiting } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

test("a removal waits, and the user's passkey approves it", async ({ page, context }, info) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/`);
  await expect(page.locator("h1")).toHaveText("1 thing needs you");
  await expect(page.locator(".tabs .n")).toHaveAttribute("data-n", "1");
  await page.click(`a[href="/approve/${id}"]`);
  await expect(page).toHaveURL(`${s.origin}/approve/${id}`);
  await expect(page.locator(".chip.p")).toContainText("waits for you");
  await expect(page.locator("h1")).toHaveText("ssh down?");
  const verifier = info.project.name === "phone" ? "Face ID" : "Touch ID";
  await expect(page.locator("button[value=approve]")).toHaveText(`Approve with ${verifier}`);
  await page.click("button[value=approve]");
  await expect(page.locator(".stamp")).toContainText("APPROVED", { timeout: 15_000 });
  await expect(page.locator("h1")).toHaveText("Done");
  const done = await app.call("moi_wait", { id, seconds: 10 });
  expect(done.structuredContent.state).toBe("done");
});

test("denying sends the reason to the session", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.click("button[value=deny]");
  await page.fill("textarea[name=reason]", "Keep it, I still use it.");
  await page.click("button[value=deny]");
  await expect(page.locator(".stamp.b")).toContainText("DENIED", { timeout: 15_000 });
  await expect(page.locator(".quote")).toHaveText("“Keep it, I still use it.”");
  const told = await app.call("moi_wait", { id, seconds: 2 });
  expect(told.structuredContent.reason).toBe("Keep it, I still use it.");
});

test("a write window lets the next removal through, and End stops it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.check("input[name=window][value='4']", { force: true });
  await expect(page.locator("[data-until]")).toContainText("Until ");
  await page.click("button[value=approve]");
  await expect(page.locator(".stamp")).toBeVisible({ timeout: 15_000 });
  const plan = (await app.call("moi_plan", { command: "ssh down" })).structuredContent.plan;
  const through = await app.call("moi_apply", { plan: plan.id });
  expect(through.structuredContent.waiting).toBeUndefined();
  expect(through.structuredContent.window).toBe(true);
  await page.goto(`${s.origin}/`);
  await expect(page.locator("text=writes without asking").first()).toBeVisible();
  await page.locator("form[action$='/end'] button").first().click();
  await expect(page.locator("text=writes without asking")).toHaveCount(0, { timeout: 5_000 });
  expect(await waiting(app, "ssh down")).toBeTruthy();
});

test("the pages need the passkey, and moving between them keeps the frame", async ({ page, context }) => {
  await passkey(context, page);
  await page.goto(`${s.origin}/grants`);
  await expect(page.locator("h1")).toHaveText("Sign in to moi");
  await page.goto(`${s.origin}/setup/${s.setupLink()}`);
  await page.click("[data-register]");
  await page.waitForURL(`${s.origin}/`);
  await expect(page.locator(".tabs, .rail").filter({ visible: true })).toHaveCount(1);
  for (const [href, title] of [["/grants", "Who may use moi"], ["/activity", "Activity"], ["/passkeys", "Passkeys"], ["/", "Nothing needs you"]]) {
    const tab = page.locator(`.tabs a[href="${href}"], .rail a[href="${href}"]:not(.logo)`).filter({ visible: true });
    await tab.click();
    await expect(page.locator("main h1")).toHaveText(title);
    await expect(tab).toHaveAttribute("aria-current", "page");
  }
  // a session ended is signed in again with the passkey
  await context.clearCookies();
  await page.goto(`${s.origin}/activity`);
  await page.click("[data-signin]");
  await expect(page.locator("main h1")).toHaveText("Activity");
});

test("moi not answering is said, with the real countdown, and the page comes back", async ({ page, context }) => {
  await page.clock.install();
  const app = await signedIn(page, context, s);
  void app;
  await page.goto(`${s.origin}/`);
  await page.route(`${s.origin}/`, (r) => r.abort());
  for (let i = 0; i < 30 && (await page.locator("main h1").textContent()) !== "moi isn't answering"; i++) await page.clock.runFor(1_000);
  await expect(page.locator("main h1")).toHaveText("moi isn't answering");
  await expect(page.locator("[data-count]")).toBeVisible();
  await page.unroute(`${s.origin}/`);
  for (let i = 0; i < 30 && (await page.locator("main h1").textContent()) !== "Nothing needs you"; i++) await page.clock.runFor(1_000);
  await expect(page.locator("main h1")).toHaveText("Nothing needs you");
});

test("the passkeys page keeps the last passkey", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/passkeys`);
  await expect(page.locator(".row[data-k^=k]")).toHaveCount(1);
  await page.locator(".row[data-k^=k] button").click();
  await expect(page.locator(".said-error")).toContainText("your only passkey");
});

test("an app that is not right is told so on the page", async ({ page }) => {
  const app = await new App(s).signUp();
  await page.goto(app.authorizeUrl().replace("S256", "plain"));
  await expect(page.locator("h1")).toHaveText("This app's request is not right");
});

test.describe("the app on the home screen", () => {
  test.use({ serviceWorkers: "allow" });
  test("its service worker keeps the assets and says moi isn't answering without a network", async ({ page, context }) => {
    await signedIn(page, context, s);
    await page.goto(`${s.origin}/`);
    await page.evaluate(async () => { await navigator.serviceWorker.ready; });
    await page.reload();
    const manifest = await (await fetch(`${s.origin}/manifest.webmanifest`)).json();
    expect(manifest.display).toBe("standalone");
    await context.setOffline(true);
    await page.goto(`${s.origin}/grants`).catch(() => {});
    await expect(page.locator("main h1")).toHaveText("moi isn't answering");
    await expect(page.locator(".circle")).toBeVisible();
    await context.setOffline(false);
  });
});
