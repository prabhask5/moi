// What a person and an app do with moi's pages, end to end, with a real passkey ceremony.
import { expect, test } from "@playwright/test";
import * as board from "./board";
import { App, Server, deny, passkey, pin, prints, signedIn, sql, title, waiting } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

const phone = () => test.info().project.name === "phone";

test("a removal waits, and the user's passkey approves it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("1 thing needs you");
  await expect(page.locator(phone() ? ".tabs em" : ".rail [aria-current] em")).toHaveText("1");
  expect(await prints(page)).toEqual(["phone a", ...Array(phone() ? 3 : 5).fill("phone ghost")]);
  await page.click(`a.btn[href="/approve/${id}"]`);
  await expect(page).toHaveURL(`${s.origin}/approve/${id}`);
  await expect(page.locator(".drain")).toContainText("left to answer");
  await expect(title(page)).toHaveText("Take down SSH from outside?");
  await expect(page.locator("#main")).toContainText("The command: moi ssh down");
  // one print for each change, white: nothing is made yet
  const planned = await prints(page);
  expect(planned.length).toBeGreaterThan(0);
  for (const p of planned) expect(p).toMatch(/ p[abc]$/);
  await expect(page.locator(".answers button[value=approve]")).toHaveText(`Approve with ${phone() ? "Face ID" : "Touch ID"}`);
  await page.click(".answers button[value=approve]");
  await expect(page.locator(".stamp")).toContainText("APPROVED", { timeout: 15_000 });
  await expect(title(page)).toHaveText("Done");
  // the same prints, in their inks
  const made = await prints(page);
  expect(made.map((p) => p.split(" ")[0])).toEqual(planned.map((p) => p.split(" ")[0]));
  for (const p of made) expect(p).toMatch(/ [a-h]$/);
  const done = await app.call("moi_wait", { id, seconds: 10 });
  expect(done.structuredContent.state).toBe("done");
});

test("denying sends the reason to the session", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  if (phone()) {
    // Back from the step that asks why leaves everything as it was
    await page.click(".answers button[value=deny]");
    await expect(page.locator("#why")).toBeVisible();
    await expect(page.locator(".answers")).toBeHidden();
    await page.click("[data-back]");
    await expect(page.locator(".answers")).toBeVisible();
  }
  await deny(page, "Keep it, I still use it.");
  await expect(page.locator(".stamp.b")).toContainText("DENIED", { timeout: 15_000 });
  await expect(page.locator(".quote")).toHaveText("Keep it, I still use it.");
  for (const p of await prints(page)) expect(p).toMatch(/ ghost$/);
  const told = await app.call("moi_wait", { id, seconds: 2 });
  expect(told.structuredContent.reason).toBe("Keep it, I still use it.");
});

test("a write window lets the next removal through, every page shows it, and End stops it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await expect(page.locator("input[name=window][value='0']")).toBeChecked();
  await page.check("input[name=window][value='4']", { force: true });
  await expect(page.locator("[data-until]")).toContainText("Until ");
  await page.click(".answers button[value=approve]");
  await expect(page.locator(".stamp")).toBeVisible({ timeout: 15_000 });
  const plan = (await app.call("moi_plan", { command: "ssh down" })).structuredContent.plan;
  const through = await app.call("moi_apply", { plan: plan.id });
  expect(through.structuredContent.waiting).toBeUndefined();
  expect(through.structuredContent.window).toBe(true);
  for (const path of ["/activity", "/passkeys", "/grants", "/"]) {
    await page.goto(`${s.origin}${path}`);
    await expect(page.locator(`.chip.w[href$="/writes"]`).filter({ visible: true })).toContainText(/^writes · \d+ h left$/);
  }
  await expect(page.locator(".row", { hasText: "writes without asking" })).toBeVisible();
  await page.locator(".row[data-k^=w-] form button").click();
  await expect(page.locator("text=writes without asking")).toHaveCount(0, { timeout: 5_000 });
  await expect(page.locator(".chip.w")).toHaveCount(0);
  expect(await waiting(app, "ssh down")).toBeTruthy();
});

test("a root window opens on Grants with the passkey, shows each command, and ends", async ({ page, context }) => {
  const app = await signedIn(page, context, s, "exec");
  await page.goto(`${s.origin}/grants`);
  await page.click("form[data-passkey^=root] button");
  await page.waitForURL(/\/root$/);
  await expect(title(page)).toHaveText("Claude, this device has root");
  expect(await prints(page)).toEqual(["match g"]);
  await app.call("moi_exec", { command: "uptime", seconds: 5 });
  // it comes by itself, without the page being loaded again
  await expect(page.locator(".ln .cmd")).toHaveText("uptime", { timeout: 6_000 });
  await page.click("form[data-end] button");
  await page.waitForURL(/\/grants$/);
  await expect(page.locator("form[data-passkey^=root]")).toBeVisible();
});

test("a page read again changes in place, and keeps what was typed and chosen", async ({ page, context }) => {
  await page.clock.install();
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a");
  await page.goto(`${s.origin}/approve/a`);
  await page.check("input[name=window][value='4']", { force: true });
  if (phone()) await page.click(".answers button[value=deny]");
  const field = page.locator(phone() ? "#why" : "#why2");
  await field.fill("Not tod");
  await page.evaluate(() => Object.assign(window, { kept: document.querySelector("#main h1") }));
  // a minute later there is a minute less, and nothing else moved
  sql(s, "UPDATE mcp_approvals SET until = until - 60 WHERE id = 'a'");
  await page.clock.runFor(11_000);
  await expect(page.locator(".drain .ft")).toContainText("57 min left to answer");
  await expect(field).toHaveValue("Not tod");
  await expect(field).toBeFocused();
  await expect(page.locator("input[name=window][value='4']")).toBeChecked();
  expect(await page.evaluate(() => (window as unknown as { kept: Element }).kept === document.querySelector("#main h1"))).toBe(true);
  // answered on another device: the page says so by itself
  board.approval(s, "a", { answer: { answer: "denied", answered: board.NOW, reason: "No." } });
  await page.clock.runFor(11_000);
  await expect(page.locator(".stamp.b")).toContainText("DENIED");
  await expect(page.locator(".panel")).toHaveCount(0);
});

test("each change gets its inks when the server says it is made", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  const applying = (made: number) => board.approval(s, "a", { answer: { answer: "approved", answered: board.NOW }, job: { state: made < 3 ? "running" : "done", changes: board.CHANGES.slice(0, made) } });
  applying(0);
  await page.goto(`${s.origin}/approve/a`);
  await expect(title(page)).toHaveText("Applying 1 of 3");
  expect(await prints(page)).toEqual(["tunnel pa", "sign pb", "bell pc"]);
  applying(1);
  await expect(title(page)).toHaveText("Applying 2 of 3");
  expect(await prints(page)).toEqual(["tunnel a", "sign pb", "bell pc"]);
  await expect(page.locator("[data-k=c0] .st")).toHaveClass(/on/);
  await expect(page.locator("[data-k=c1] .st")).toHaveClass(/run/);
  applying(3);
  await expect(title(page)).toHaveText("Done");
  expect(await prints(page)).toEqual(["tunnel a", "sign e", "bell c"]);
  await expect(page.locator("main")).toContainText("7f3a");
});

test("the server changed: the new plan, and what fell away", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a", { plan: { remade: true, was: board.CHANGES, changes: board.CHANGES.slice(0, 2) } });
  await page.goto(`${s.origin}/approve/a`);
  await expect(title(page)).toHaveText("The server changed, so here is the new plan");
  await expect(page.locator(".body")).toContainText("It's 1 change fewer.");
  await expect(page.locator("s")).toHaveText("Uptime Kuma");
  expect(await prints(page)).toEqual(["tunnel pa", "sign pb", "bell ghost"]);
  await expect(page.locator(".answers button[value=approve]")).toHaveText("Approve the new plan");
});

test("the moi PIN approves where no passkey works: six locks, a wrong one said", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  pin(s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.check("input[name=window][value='4']", { force: true });
  await page.locator("a[data-pin]").filter({ visible: true }).click();
  await expect(title(page)).toHaveText("Your moi PIN");
  await expect(page.locator("[data-for]")).toHaveText("It approves: Take down SSH from outside");
  const type = async (pin: string) => { for (const k of pin) await page.click(`[data-key="${k}"]`); };
  await type("24");
  expect(await prints(page)).toEqual(["lock b", "lock a", ...Array(4).fill("lock ghost")]);
  await page.click('[data-key="⌫"]');
  expect(await prints(page)).toEqual(["lock b", ...Array(5).fill("lock ghost")]);
  await type("11111");
  await expect(page.locator(".said-error")).toHaveText("That's not it. 4 tries left.");
  await expect.poll(() => prints(page)).toEqual(Array(6).fill("lock ghost"));
  // a keyboard types it too
  await page.keyboard.type("246810");
  await expect(page.locator(".stamp")).toContainText("APPROVED", { timeout: 15_000 });
  // with the window that was chosen on the approval's page
  await expect(page.locator(".chip.w").filter({ visible: true })).toContainText("writes · ");
});

test("the PIN takes a typed secret along, and never leaves without it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  pin(s);
  const id = await waiting(app, "secret set cloudflare_api_token");
  await page.goto(`${s.origin}/approve/${id}`);
  const instead = page.locator("a[data-pin]").filter({ visible: true });
  await instead.click();
  await expect(page).toHaveURL(`${s.origin}/approve/${id}`);
  await page.fill("input[type=password]", "FAKEtokenFAKEtokenFAKEtokenFAKEtoken1234");
  const sent = page.waitForRequest((r) => r.url().endsWith("/pin") && r.method() === "POST");
  await instead.click();
  await expect(title(page)).toHaveText("Your moi PIN");
  await page.keyboard.type("246810");
  const body = (await sent).postDataJSON();
  expect(body.purpose).toBe(`approve:${id}`);
  expect(Object.entries(body.form).find(([k]) => k.startsWith("secret:"))?.[1]).toBe("FAKEtokenFAKEtokenFAKEtokenFAKEtoken1234");
});

test("a link to the PIN's page approves nothing: it only signs in", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  pin(s);
  const id = await waiting(app, "ssh down");
  await context.clearCookies();
  await page.goto(`${s.origin}/pin?purpose=approve:${id}&then=/approve/${id}`);
  await expect(page.locator("[data-for]")).toBeHidden();
  await page.keyboard.type("246810");
  await expect(page.locator(".drain")).toContainText("left to answer");
  await expect(title(page)).toHaveText("Take down SSH from outside?");
});

test("digits typed before leaving the PIN's page are gone, and a yes too late says so", async ({ page, context }) => {
  await signedIn(page, context, s);
  pin(s);
  board.grants(s);
  board.approval(s, "a");
  await page.goto(`${s.origin}/approve/a`);
  const instead = page.locator("a[data-pin]").filter({ visible: true });
  await instead.click();
  await expect(title(page)).toHaveText("Your moi PIN");
  await page.keyboard.type("246");
  await page.goBack();
  await expect(title(page)).toHaveText("Remove the name photos?");
  await instead.click();
  await expect(title(page)).toHaveText("Your moi PIN");
  board.approval(s, "a", { answer: { answer: "denied", answered: board.NOW } });
  await page.keyboard.type("246810");
  await expect(page.locator(".said-error")).toHaveText("it was answered already, or ran out");
  // on the approval's own page, which shows how it ended
  await expect(page.locator(".stamp.b")).toContainText("DENIED");
});

test("an open page never approves a plan it did not show", async ({ page, context }) => {
  await page.clock.install();
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  // the plan is made again behind the open page
  sql(s, `UPDATE mcp_plans SET plan = json_set(plan, '$.remade', json('true'), '$.changes[0].what', 'Something else') WHERE id = (SELECT plan FROM mcp_approvals WHERE id = '${id}')`);
  await page.click(".answers button[value=approve]");
  await page.clock.runFor(2_000);
  await expect(title(page)).toHaveText("The server changed, so here is the new plan");
  await expect(page.locator("main")).toContainText("Something else");
  expect((await app.call("moi_wait", { id, seconds: 1 })).structuredContent.state).toBe("waiting");
});

test("the step that asks why ends with its page", async ({ page, context }) => {
  test.skip(!phone(), "a computer asks beside the question");
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a");
  board.approval(s, "b");
  await page.goto(`${s.origin}/approve/a`);
  await page.click(".answers button[value=deny]");
  await page.click(".top .logo");
  await page.click('a.btn[href="/approve/b"]');
  await expect(page.locator(".body:not(.leave) .answers")).toBeVisible();
  await expect(page.locator(".body:not(.leave) .asked")).toBeVisible();
});

test("End that did not work says so, and stays", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.root(s);
  await page.goto(`${s.origin}/grants/claude/root`);
  await page.route("**/windows/*/end", (r) => r.fulfill({ status: 503, json: { ok: false, error: "moi's state cannot be written" } }));
  await page.click("form[data-end] button");
  await expect(page.locator(".said-error")).toHaveText("moi's state cannot be written");
  await expect(page).toHaveURL(/\/root$/);
  expect(await prints(page)).toEqual(["match g"]);
});

test("a secret is typed on the page, and goes with the approval", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "secret set cloudflare_api_token");
  await page.goto(`${s.origin}/approve/${id}`);
  expect(await prints(page)).toEqual(["envelope h"]);
  await page.click(".answers button[value=approve]");
  await expect(page.locator(".sheet")).toHaveCount(0);
  await page.fill("input[type=password]", "FAKEtokenFAKEtokenFAKEtokenFAKEtoken1234");
  // Enter saves and approves: it is never the first button, which denies
  await page.press("input[type=password]", "Enter");
  await expect(title(page)).not.toContainText("Save a new", { timeout: 15_000 });
  expect(await page.content()).not.toContain("FAKEtoken");
});

test("the pages need the passkey, and moving between them keeps the frame", async ({ page, context }) => {
  await passkey(context, page);
  await page.goto(`${s.origin}/grants`);
  await expect(title(page)).toHaveText("Sign in to moi");
  await page.goto(`${s.origin}/setup/${s.setupLink()}`);
  await page.click("[data-register]");
  await page.waitForURL(`${s.origin}/`);
  await expect(page.locator(".tabs, .rail").filter({ visible: true })).toHaveCount(1);
  for (const [href, words] of [["/grants", "Nobody may use moi"], ["/activity", "Activity"], ["/passkeys", "Passkeys"], ["/", "Nothing needs you"]]) {
    const tab = page.locator(`.tabs a[href="${href}"], .rail .to[href="${href}"]`).filter({ visible: true });
    await tab.click();
    await expect(title(page)).toHaveText(words);
    await expect(tab).toHaveAttribute("aria-current", "page");
  }
  // back and forward are the browser's own
  await page.goBack();
  await expect(title(page)).toHaveText("Passkeys");
  await page.goForward();
  await expect(title(page)).toHaveText("Nothing needs you");
  // a session ended is signed in again with the passkey, and what it was is told to nobody before
  await context.clearCookies();
  await page.goto(`${s.origin}/activity`);
  await expect(page.locator(".tabs, .rail")).toHaveCount(0);
  await page.click("[data-signin]");
  await expect(title(page)).toHaveText("Activity");
});

test("a page slow to come has its shape before it", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await page.route("**/grants", async (r) => {
    await new Promise((ok) => setTimeout(ok, 900));
    await r.continue();
  });
  await page.locator('.tabs a[href="/grants"], .rail .to[href="/grants"]').filter({ visible: true }).click();
  await expect(page.locator(".skel")).toBeVisible();
  await expect(page.locator(".skel [role=status]")).toHaveText("Reading from the server");
  await expect(title(page)).toHaveText("Who may use moi");
  await expect(page.locator(".skel")).toHaveCount(0);
});

test("moi not answering is said, with the real countdown, and the page comes back as it was", async ({ page, context }) => {
  await page.clock.install();
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a");
  await page.goto(`${s.origin}/approve/a`);
  await page.check("input[name=window][value='12']", { force: true });
  await page.route(`${s.origin}/approve/a`, (r) => r.abort());
  const now = () => title(page).textContent();
  for (let i = 0; i < 40 && (await now()) !== "moi isn't answering"; i++) await page.clock.runFor(1_000);
  await expect(title(page)).toHaveText("moi isn't answering");
  await expect(page.locator("[data-count]")).toBeVisible();
  expect(await prints(page)).toEqual(["plug a"]);
  await page.unroute(`${s.origin}/approve/a`);
  for (let i = 0; i < 30 && (await now()) !== "Remove the name photos?"; i++) await page.clock.runFor(1_000);
  await expect(title(page)).toHaveText("Remove the name photos?");
  await expect(page.locator("input[name=window][value='12']")).toBeChecked();
  await expect(page.locator(".answers button[value=approve]")).toBeEnabled();
  if (phone()) await expect(page.locator(".top")).toContainText("the real server");
});

test("going elsewhere while moi does not answer keeps saying so", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/grants`);
  await page.route(/\/(activity|passkeys)$/, async (r) => {
    await new Promise((ok) => setTimeout(ok, 400));
    await r.abort();
  });
    await page.locator(`.tabs a[href="/activity"], .rail .to[href="/activity"]`).filter({ visible: true }).click();
  await expect(title(page)).toHaveText("moi isn't answering");
  await page.route(`${s.origin}/`, async (r) => {
    await new Promise((ok) => setTimeout(ok, 400));
    await r.abort();
  });
  await page.locator(phone() ? ".top .logo" : ".rail .logo").click();
  await page.waitForTimeout(900);
  await expect(title(page)).toHaveText("moi isn't answering");
  await expect(page.locator("[data-count]")).toBeVisible();
  // it answers again: one tap, and the page and its header are back
  await page.unrouteAll({ behavior: "ignoreErrors" });
  await page.click("[data-try]");
  await expect(title(page)).toHaveText("Nothing needs you");
  if (phone()) await expect(page.locator(".top")).toContainText("the real server");
});

test("the passkeys page keeps the last passkey", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/passkeys`);
  await expect(page.locator(".row[data-k^=k-]")).toHaveCount(1);
  await page.locator(".row[data-k^=k-] button").click();
  await expect(page.locator(".said-error")).toContainText("your only passkey");
});

test("an app that is not right is told so on the page", async ({ page }) => {
  const app = await new App(s).signUp();
  await page.goto(app.authorizeUrl().replace("S256", "plain"));
  await expect(title(page)).toHaveText("This app's request is not right");
});

test("what an app may do is chosen on its page, and the chosen print has the inks", async ({ page, context }) => {
  await signedIn(page, context, s);
  const app = await new App(s, "ChatGPT").signUp();
  await page.goto(app.authorizeUrl());
  await expect(title(page)).toHaveText("What may ChatGPT do?");
  expect(await prints(page)).toEqual(["loupe pa", "bulb pb", "pencil g", "match pc"]);
  await page.locator(".level", { hasText: "read" }).click();
  expect(await prints(page)).toEqual(["loupe c", "bulb pb", "pencil pa", "match pc"]);
  await expect(page.locator("[data-said]")).toContainText("Nothing changes");
  // Cancel goes back to the app with a no
  await page.route("https://claude.example/**", (r) => r.fulfill({ body: "ok" }));
  await page.click("button[value=cancel]");
  await page.waitForURL((u) => u.hostname === "claude.example" && u.searchParams.get("error") === "access_denied");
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
    await expect(title(page)).toHaveText("moi isn't answering");
    expect(await prints(page)).toEqual(["plug a"]);
    await context.setOffline(false);
    await page.click("[data-try]");
    await expect(title(page)).toHaveText("Who may use moi");
    await expect(page.locator(".tabs, .rail").filter({ visible: true })).toHaveCount(1);
  });
});
