// What every app of one person has the same: the passcode and the lock, messages, no signal, other devices,
// a new version, a page that breaks. The contract is docs/one-person-apps.md of standards. ARCHITECTURE.md
// § The app (Getting in, Messages).
import { expect, test, type Page } from "@playwright/test";
import { open, play } from "./demo";
import { PASSCODE, Server, setUp, sql, title, types, view } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(async ({ page }) => {
  // a request that a test holds back is let go before its server stops
  await page.unrouteAll({ behavior: "ignoreErrors" }).catch(() => {});
  await s.stop();
});
const digits = (page: Page) => page.locator(".digits").last();
const full = (page: Page) => digits(page).locator("i.on").count();
const signOut = (page: Page) => page.context().clearCookies();

test("the keypad has no words and no button that sends: the last digit opens moi, typed or tapped", async ({ page, context }) => {
  await setUp(page, context, s, { key: false });
  await signOut(page);
  await page.goto(`${s.origin}/`);
  await digits(page).waitFor();
  expect((await page.locator(".gate").innerText()).replace(/[\d\s]/g, "")).toBe("Delete");
  await page.keyboard.type(PASSCODE);
  await expect(title(page)).toHaveText("Nothing needs you", { timeout: 15_000 });
  await expect(page.locator(".gate-out")).toHaveCount(0);
  await expect(page).toHaveTitle("moi");
});

test("a wrong passcode is said and gone; after five, everybody waits, the countdown runs, and a reload forgets nothing", async ({ page, context }) => {
  await setUp(page, context, s);
  await signOut(page);
  await page.goto(`${s.origin}/`);
  for (let i = 0; i < 4; i++) {
    await types(page, "111111");
    await expect(page.locator(".tells")).toHaveText("Not that one.", { timeout: 10_000 });
    await expect.poll(() => full(page)).toBe(0);
  }
  await types(page, "111111");
  await expect(page.locator(".tells")).toHaveText(/^Too many tries\. Again in \d+ seconds\.$/, { timeout: 10_000 });
  const left = async () => Number((await page.locator(".tells").innerText()).match(/\d+/)![0]);
  const was = await left();
  await expect.poll(left, { timeout: 5000 }).toBeLessThan(was);
  await page.keyboard.type("402");
  expect(await full(page)).toBe(0);
  await page.reload();
  await expect(page.locator(".tells")).toContainText("Too many tries.");
  // the passkey goes on working meanwhile
  await page.getByRole("button", { name: "Use a passkey" }).click();
  await expect(title(page)).toHaveText("Nothing needs you", { timeout: 15_000 });
});

test("a passcode of up to twelve digits is chosen, twice the same, and changes with the one there is", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings/passcode`);
  await view(page).getByRole("button", { name: /Change it/ }).click();
  const asked = page.locator(".gate-pad h1");
  await expect(asked).toHaveText("Your passcode now");
  await types(page);
  await expect(asked).toHaveText("The new one", { timeout: 10_000 });
  await page.waitForTimeout(450);
  for (let i = 0; i < 8; i++) await page.getByRole("button", { name: "Longer" }).click();
  await expect(digits(page).locator("i")).toHaveCount(12);
  await types(page, "123456789012");
  await expect(asked).toHaveText("Once more");
  await page.waitForTimeout(450);
  await types(page, "123456789013");
  await expect(page.locator(".tells")).toContainText("That was another one.");
  await expect(asked).toHaveText("The new one");
  await page.waitForTimeout(900);
  await page.getByRole("button", { name: "Longer" }).click();
  await types(page, "1234567");
  await expect(asked).toHaveText("Once more");
  await page.waitForTimeout(450);
  await types(page, "1234567");
  await expect(page).toHaveURL(`${s.origin}/settings/passcode`, { timeout: 15_000 });
  await signOut(page);
  await page.goto(`${s.origin}/`);
  await expect(digits(page).locator("i")).toHaveCount(7);
  await types(page, "1234567");
  await expect(title(page)).toHaveText("Nothing needs you", { timeout: 15_000 });
});

test("whoever has only a passkey is asked once to choose a passcode", async ({ page, context }) => {
  await setUp(page, context, s);
  sql(s, "DELETE FROM mcp_secrets");
  await page.evaluate(() => localStorage.clear());
  await page.goto(`${s.origin}/`);
  await expect(page.locator(".gate-pad h1")).toHaveText("Choose a passcode");
  await page.getByRole("button", { name: "Not now" }).click();
  await expect(title(page)).toHaveText("Nothing needs you");
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("Nothing needs you");
});

test("the lock is off until it is switched on, asks after its time out of sight, and opens with no signal", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings`);
  await page.reload();
  await expect(title(page)).toHaveText("Settings");
  await view(page).getByRole("switch", { name: "Lock" }).click();
  await expect(view(page).getByRole("switch", { name: "Lock" })).toHaveAttribute("aria-checked", "true");
  await expect(view(page)).toContainText("after five minutes away");
  // away for six minutes
  const away = () =>
    page.evaluate(() => {
      Object.defineProperty(document, "hidden", { value: true, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
      localStorage.setItem("moi:seen", String(Date.now() - 360_000));
      Object.defineProperty(document, "hidden", { value: false, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
  await away();
  const lock = page.locator(".gate.locked");
  await expect(lock).toBeVisible();
  // nothing behind it can be reached or read
  expect(await page.locator("#stage").evaluate((e: HTMLElement) => e.inert)).toBe(true);
  s.halt();
  await types(page, "111111");
  await expect(lock.locator(".tells")).toHaveText("Not that one.", { timeout: 15_000 });
  await expect.poll(() => full(page)).toBe(0);
  await types(page);
  await expect(lock).toHaveCount(0, { timeout: 15_000 });
  await expect(title(page)).toHaveText("Settings");
});

test("a risky button asks in one window, a wrong passcode asks again there, and Stay does nothing", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/server/secrets`);
  const show = view(page).locator('[data-do="show"]').first(), sheet = page.getByRole("dialog");
  await show.click();
  await sheet.getByRole("button", { name: "Stay" }).click();
  await expect(sheet).toHaveCount(0);
  await show.click();
  await types(page, "111111");
  await expect(sheet.locator(".tells")).toHaveText("Not that one.", { timeout: 10_000 });
  await expect.poll(() => full(page)).toBe(0);
  await types(page);
  await expect(view(page).locator(".shown")).toBeVisible({ timeout: 10_000 });
});

test("what can be taken back is done at once and offers Undo", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps/bookorbit`);
  await page.route("**/api/v1/act", (r) => r.fulfill({ json: { ok: true } }));
  await view(page).locator('[data-do="stop"]').click();
  await page.getByRole("dialog").getByRole("button", { name: "Stop it" }).click();
  await expect(page.locator(".say")).toContainText("BookOrbit is off.");
  const undone = page.waitForRequest((r) => r.url().endsWith("/act") && r.postDataJSON().what === "apps start");
  await page.locator(".say").getByRole("button", { name: "Undo" }).click();
  await undone;
  await expect(page.locator(".say")).toHaveCount(0);
});

test("a new version says so, always, and never loads itself", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toBeVisible();
  await page.route("**/api/v1/instance", async (r) => {
    const is = await r.fetch().catch(() => null);
    return is ? r.fulfill({ json: { ...(await is.json()), build: "another" } }) : r.abort();
  });
  let loaded = 0;
  page.on("load", () => loaded++);
  // the server starts again as another version, while the app is open and in front
  s.halt();
  await page.waitForTimeout(1200);
  await s.go();
  await expect(page.locator(".say", { hasText: "A new version is ready." })).toBeVisible({ timeout: 30_000 });
  await page.waitForTimeout(1500);
  expect(loaded).toBe(0);
  await page.locator(".say").getByRole("button", { name: "Reload" }).click();
  await expect.poll(() => loaded).toBe(1);
});

test("a session that another device ended deletes what this one kept, and says so", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toBeVisible();
  await expect.poll(() => page.evaluate(() => localStorage.getItem("moi:state") !== null)).toBe(true);
  sql(s, "DELETE FROM app_sessions");
  await expect(digits(page)).toBeVisible({ timeout: 20_000 });
  await expect(page.locator(".say")).toContainText("You are signed out.");
  expect(await page.evaluate(() => localStorage.getItem("moi:state"))).toBeNull();
  // signed in again, that is no longer so
  await types(page);
  await expect(title(page)).toBeVisible();
  await expect(page.locator(".say")).toHaveCount(0, { timeout: 1500 });
});

test("a page that breaks takes only itself, and has a way on", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.route("**/api/v1/state", async (r) => {
    // the test may be over while the server still answers
    const state = await r.fetch({ maxRetries: 3 }).then((is) => is.json()).catch(() => null);
    await r.fulfill({ json: { ...state, logs: { today: 1, changes: null, jobs: null } } }).catch(() => {});
  });
  await page.route("**/api/v1/live", (r) => r.abort());
  await page.goto(`${s.origin}/server/logs`);
  await expect(title(page)).toHaveText("This page went dark");
  await view(page).getByRole("button", { name: "Try again" }).click();
  await expect(title(page)).toHaveText("This page went dark");
  await page.locator('[data-go="/apps"]').last().click();
  await expect(title(page)).not.toHaveText("This page went dark");
});

test("night follows the device until it is changed here, and is there before the first picture", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings`);
  const night = view(page).getByRole("switch", { name: "Night" }), paper = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const day = await paper();
  await night.click();
  await expect.poll(paper).not.toBe(day);
  await page.reload();
  expect(await page.evaluate(() => document.documentElement.className)).toContain("dark");
  await view(page).getByRole("switch", { name: "Night" }).click();
  expect(await page.evaluate(() => localStorage.getItem("moi:night"))).toBeNull();
});

test("how soon the lock asks is chosen from the list, and calling it off changes nothing", async ({ page, context }) => {
  await setUp(page, context, s);
  // a device that was signed in before it had a lock doesn't know the passcode
  await page.evaluate(() => localStorage.removeItem("moi:lock"));
  await page.goto(`${s.origin}/settings/passcode`);
  const list = view(page).getByRole("combobox", { name: "Ask for it" });
  await expect(list).toHaveValue("null");
  await list.selectOption("60");
  await expect(page.getByRole("dialog")).toContainText("Lock moi on this device?");
  await page.getByRole("dialog").getByRole("button", { name: "Not now" }).click();
  await expect(list).toHaveValue("null");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await list.selectOption("0");
  await expect(page.getByRole("dialog")).toBeVisible();
  await types(page);
  await expect(page.getByRole("dialog")).toHaveCount(0, { timeout: 10_000 });
  await expect(list).toHaveValue("0");
  await page.goto(`${s.origin}/settings`);
  await expect(page.locator(".gate.locked")).toBeVisible();
  await types(page, PASSCODE);
  await expect(view(page)).toContainText("Asks for your passcode at once.", { timeout: 10_000 });
});

test("what the server refuses is said, with Try again, and a message that is leaving takes no press", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  const asked: string[] = [], wrong: string[] = [];
  page.on("pageerror", (e) => wrong.push(e.message));
  await page.route("**/api/v1/act", async (r) => {
    asked.push(r.request().postDataJSON().what);
    return asked.length === 1 ? r.fulfill({ status: 409, json: { error: { code: "not_done", message: "another change is running: a backup." } } }) : r.continue();
  });
  await view(page).locator('[data-k="app-bookorbit"]').getByRole("button", { name: "Restart" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Restart it" }).click();
  const says = page.getByRole("alert").filter({ hasText: "That was not done." });
  await expect(says).toContainText("Another change is running: a backup.");
  await says.getByRole("button", { name: "Try again" }).evaluate((b: HTMLElement) => (b.click(), b.click()));
  await expect(says).toHaveCount(0);
  await expect.poll(() => s.moi("log"), { timeout: 15_000 }).toContain("moi apps changed app BookOrbit");
  expect(asked).toEqual(["apps restart", "apps restart"]);
  expect(wrong).toEqual([]);
});

test("a message never covers a question, and is there again after it", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  const restart = view(page).locator('[data-k="app-bookorbit"]').getByRole("button", { name: "Restart" });
  await expect(restart).toBeVisible();
  await page.evaluate(async () => {
    const at = document.querySelector<HTMLScriptElement>('script[src$="/app.js"]')!.src.replace(/app\.js$/, "messages.js"), { MSG, say } = await import(at);
    say("more", MSG.more(1));
  });
  const says = page.getByText("One more thing needs you.");
  await expect(says).toBeVisible();
  await restart.click();
  await expect(says).toBeHidden();
  await page.getByRole("dialog").getByRole("button", { name: "Stay" }).click();
  await expect(says).toBeVisible();
  // on Home they all stand themselves
  await page.locator('[data-go="/"]').last().click();
  await expect(says).toHaveCount(0);
});

test("messages come one at a time, and a page that is long to come shows the prints that turn", async ({ page, context }) => {
  await open(context, page, s, "/");
  await play(page, "home");
  await page.waitForTimeout(600);
  const base = "document.querySelector('script[type=module]').src.replace(/app\\.js$/, '')";
  await page.evaluate(`import(${base} + "messages.js").then((m) => { m.say("a", m.MSG.plain("First.")); m.say("b", m.MSG.plain("Second.")); })`);
  await expect(page.locator(".say")).toHaveText("First.");
  await expect(page.locator(".say")).toHaveCount(1);
  await expect(page.locator(".say")).toHaveText("Second.", { timeout: 6000 });
  // the whole app isn't there yet
  await setUp(page, context, s);
  await page.route("**/api/v1/state", async (r) => (await new Promise((ok) => setTimeout(ok, 2500)), r.continue()));
  await page.goto(`${s.origin}/apps`);
  await expect(page.locator(".way canvas").first()).toBeVisible();
  await expect(title(page)).toBeVisible({ timeout: 10_000 });
  await expect(page.locator(".way")).toHaveCount(0);
});
