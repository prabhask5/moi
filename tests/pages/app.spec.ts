// The app on a server: what a person does with it, end to end, with a real passkey ceremony, a real MCP
// client, and moi's own state behind it. How each page looks and moves is `approved.spec.ts` and
// `demo.spec.ts`. ARCHITECTURE.md § The app.
import { expect, test, type Page } from "@playwright/test";
import { open, play, troubles } from "./demo";
import { App, Server, deny, pin, setUp, signedIn, sql, title, view, waiting } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

const phone = () => test.info().project.name === "phone";
const does = (page: Page, what: string) => view(page).locator(`[data-do="${what}"]`);
/** What the page's large prints show: `picture inks`. */
const prints = (page: Page) => view(page).locator(".art canvas[data-p]").evaluateAll((all) => all.map((c) => JSON.parse((c as HTMLElement).dataset.p!)).map((p) => `${p.n} ${p.v}`));
/** The shape of a value: its keys and kinds, without what they hold. */
type Shape = string | { [key: string]: Shape } | Shape[];

test("a first passkey, then moi opens, and every page draws what this server has", async ({ page, context }) => {
  const wrong = troubles(page);
  await setUp(page, context, s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  for (const at of ["/apps", "/mcp-sessions", "/server", "/server/metrics", "/server/backups", "/server/adguard", "/server/secrets", "/server/logs", "/server/devbox", "/settings"]) {
    await page.goto(`${s.origin}${at}`);
    await expect(title(page), at).toBeVisible();
    if (["/server/adguard", "/server/devbox"].includes(at)) {
      // this server has neither
      await expect(title(page)).toHaveText("moi has no such page");
      continue;
    }
    const text = await view(page).innerText();
    expect(text, at).not.toMatch(/undefined|NaN|\[object|\bnull\b/);
    expect(text.trim().length, at).toBeGreaterThan(20);
  }
  const app = await page.evaluate(async () => (await (await fetch("/api/state")).json()).apps[0]);
  await page.goto(`${s.origin}/apps/${app.id}`);
  await expect(title(page)).toHaveText(app.name);
  expect(wrong).toEqual([]);
});

test("the state of a server has the shape of the demo's, so the demo is the app", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  const [real, demo] = (await page.evaluate(`(async () => {
    const base = document.querySelector("script[type=module]").src.replace(/app\\.js$/, "");
    const { fresh } = await import(base + "world.js");
    return [await (await fetch("/api/state")).json(), JSON.parse(JSON.stringify(fresh()))];
  })()`)) as [Shape, Shape];
  const kind = (v: unknown) => (v === null ? "null" : Array.isArray(v) ? "list" : typeof v);
  const off: string[] = [];
  const same = (a: unknown, b: unknown, at: string) => {
    if (a === null || b === null || a === undefined || b === undefined) return;
    if (kind(a) !== kind(b)) return void off.push(`${at}: ${kind(a)} here, ${kind(b)} in the demo`);
    if (Array.isArray(a) && Array.isArray(b)) {
      if (a.length && b.length) same(a[0], b[0], `${at}[]`);
    } else if (kind(a) === "object") {
      for (const key of Object.keys(a as object)) if (!(key in (b as object)) && !MORE.has(`${at}.${key}`)) off.push(`${at}.${key}: not in the demo`);
      for (const key of Object.keys(b as object)) {
        if (!(key in (a as object))) off.push(`${at}.${key}: only in the demo`);
        same((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key], `${at}.${key}`);
      }
    }
  };
  same(real, demo, "state");
  expect(off).toEqual([]);
});
/** The time, which the demo has a clock of its own for. */
const MORE = new Set(["state.now"]);

test("a port to open waits, and the user's passkey approves it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "firewall open 8443");
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("1 thing needs you");
  await expect(page.locator(phone() ? ".tabs em" : "#rail [aria-current] em")).toHaveText("1");
  await view(page).locator(`[data-go="/approve/${id}"]`).click();
  await expect(page).toHaveURL(`${s.origin}/approve/${id}`);
  await expect(title(page)).toHaveText("Open port 8443 in the firewall?");
  await expect(view(page)).toContainText("left to answer");
  await expect(does(page, "approve")).toHaveText(phone() ? "Approve" : "Approve with Touch ID");
  // one print for each change, white: nothing is made yet
  const planned = await prints(page);
  expect(planned.length).toBeGreaterThan(0);
  for (const p of planned) expect(p).toMatch(/ p[abc]$/);
  await does(page, "approve").click();
  await expect(title(page)).toHaveText("Done", { timeout: 15_000 });
  // the same prints, in their inks, and the stamp
  const made = await prints(page);
  expect(made.map((p) => p.split(" ")[0])).toEqual(planned.map((p) => p.split(" ")[0]));
  for (const p of made) expect(p).toMatch(/ [a-h]$/);
  await expect(view(page).locator("canvas.stamp")).toBeVisible();
  expect((await app.call("moi_wait", { id, seconds: 10 })).structuredContent.state).toBe("done");
});

test("denying sends the reason to the session, and nothing is changed", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "firewall open 8443");
  await page.goto(`${s.origin}/approve/${id}`);
  if (phone()) {
    // Back from the step that asks why leaves everything as it was
    await does(page, "denying").click();
    await expect(view(page).locator("textarea[name=reason]")).toBeVisible();
    await view(page).locator('.back[data-do="undeny"]').click();
    await expect(does(page, "approve")).toBeVisible();
  }
  await deny(page, "Keep it, I still use it.");
  await expect(view(page).locator("canvas.stamp")).toBeVisible({ timeout: 15_000 });
  await expect(view(page)).toContainText("Keep it, I still use it.");
  const told = await app.call("moi_wait", { id, seconds: 2 });
  expect(told.structuredContent.reason).toBe("Keep it, I still use it.");
});

test("what waits comes up by itself, and is gone when it is answered elsewhere", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  await page.evaluate(() => Object.assign(window, { kept: true }));
  const id = await waiting(app, "firewall open 8443");
  await expect(title(page)).toHaveText("1 thing needs you", { timeout: 5_000 });
  sql(s, `UPDATE mcp_approvals SET until = 1 WHERE id = '${id}'`);
  await expect(title(page)).not.toHaveText("1 thing needs you", { timeout: 8_000 });
  // the page was never loaded again
  expect(await page.evaluate(() => (window as unknown as { kept?: boolean }).kept)).toBe(true);
});

test("a write window lets the next one through, every page shows it, and End stops it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "firewall open 8443");
  await page.goto(`${s.origin}/approve/${id}`);
  await view(page).locator(".choice button, .seg button", { hasText: "4 h" }).click();
  await does(page, "approve").click();
  await expect(title(page)).toHaveText("Done", { timeout: 15_000 });
  const plan = (await app.call("moi_plan", { command: "firewall open 8443" })).structuredContent.plan;
  const through = await app.call("moi_apply", { plan: plan.id });
  expect(through.structuredContent.waiting).toBeUndefined();
  expect(through.structuredContent.window).toBe(true);
  for (const at of ["/apps", "/server", "/"]) {
    await page.goto(`${s.origin}${at}`);
    await expect(page.locator(".chip.writes").first()).toContainText(/^writes · \d+ h/);
  }
  await page.locator(".chip.writes").first().click();
  await does(page, "end:writes").click();
  await expect(page.locator(".chip.writes")).toHaveCount(0, { timeout: 5_000 });
  expect(await waiting(app, "firewall open 8443")).toBeTruthy();
});

test("a root window opens with the passkey, shows each command as it comes, and ends", async ({ page, context }) => {
  const app = await signedIn(page, context, s, "exec");
  await page.goto(`${s.origin}/mcp-sessions`);
  await does(page, "root").click();
  await page.waitForURL(/\/root$/);
  await app.call("moi_exec", { command: "uptime", seconds: 5 });
  await expect(view(page).locator(".cmd", { hasText: "uptime" })).toBeVisible({ timeout: 6_000 });
  await does(page, "end:root").click();
  await expect(page.locator(".chip.full")).toHaveCount(0, { timeout: 5_000 });
});

test("an open page never approves a plan it did not show", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "firewall open 8443");
  await page.goto(`${s.origin}/approve/${id}`);
  await expect(does(page, "approve")).toBeVisible();
  // the plan is another by the time of the yes
  await page.route("**/api/act", async (route) => {
    const body = JSON.parse(route.request().postData()!);
    body.about.shown = "another";
    await route.continue({ postData: JSON.stringify(body) });
  });
  await does(page, "approve").click();
  await expect(page.locator(".toast")).toBeVisible();
  expect((await app.call("moi_wait", { id, seconds: 1 })).structuredContent.state).not.toBe("done");
});

test("the moi PIN opens moi where no passkey works, and locks after five wrong ones", async ({ page }) => {
  test.skip(!phone(), "the same page on both");
  s.setupLink();
  pin(s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("Welcome back");
  await view(page).getByRole("button", { name: "Use your PIN" }).click();
  const type = async (digits: string) => {
    for (const d of digits) await view(page).locator(`[data-key="${d}"]`).click();
  };
  await type("111111");
  await expect(view(page)).toContainText("That is not it. 4 tries left.");
  await type("246810");
  await expect(page.locator(phone() ? ".tabs" : "#rail button").first()).toBeVisible({ timeout: 10_000 });
  await page.context().clearCookies();
  await page.goto(`${s.origin}/pin`);
  await type("111111");
  for (const left of ["4 tries", "3 tries", "2 tries", "1 try"]) {
    await expect(view(page)).toContainText(`${left} left`);
    await type("111111");
  }
  await expect(title(page)).toHaveText("The PIN is locked");
});

test("a secret is shown for a moment after the passkey, and replaced", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/server/secrets`);
  await view(page).locator('[data-do="show"][data-on="kuma_password"]').first().click();
  await expect(view(page)).toContainText("FAKE", { timeout: 10_000 });
  await page.goto(`${s.origin}/server/logs`);
  await expect(view(page)).not.toContainText("FAKE");
  await expect(view(page)).toContainText(/kuma_password|Uptime Kuma/);
});

test("an app is restarted from its card, and the log says who did it", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await view(page).locator('[data-k="app-bookorbit"]').getByRole("button", { name: "Restart" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Restart" }).click();
  await expect.poll(() => s.moi("log"), { timeout: 15_000 }).toContain("moi apps changed app BookOrbit");
  expect(s.moi("log")).toContain(phone() ? "you, iPhone" : "you, Mac");
  await page.goto(`${s.origin}/server/logs`);
  await expect(view(page)).toContainText("BookOrbit");
});

test("moi not answering is said, with the real countdown, and the page comes back as it was", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toBeVisible();
  const was = await title(page).innerText();
  s.halt();
  await expect(title(page)).toHaveText("moi isn't answering", { timeout: 15_000 });
  await expect(view(page)).toContainText(/\d+ s/);
  await s.go();
  await expect(title(page)).toHaveText(was, { timeout: 15_000 });
});

test("what moi asks for is said at once where moi has stopped, and Terminal is offered", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.route("**/api/{state,live}", (r) => r.fulfill({ status: 502, contentType: "application/json", body: '{"ok":false,"stopped":true,"error":"x"}' }));
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toHaveText("moi has stopped");
  await page.unroute("**/api/{state,live}");
  await expect(title(page)).not.toHaveText("moi has stopped", { timeout: 15_000 });
});

test("an app that asks to come in is let in by its six signs", async ({ page, context }) => {
  await setUp(page, context, s);
  const app = new App(s);
  await page.goto(`${s.origin}/pair?name=moi%20for%20iPhone&challenge=${app.challenge}`);
  await expect(title(page)).toHaveText("Let moi for iPhone in?");
  expect(await view(page).locator(".signs li").count()).toBe(6);
  await does(page, "pair:yes").click();
  await expect(title(page)).toHaveText("moi for iPhone is in", { timeout: 10_000 });
  const r = await fetch(`${s.origin}/api/v1/pair`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ verifier: app.verifier }) });
  const { token } = await r.json();
  expect((await fetch(`${s.origin}/api/v1/state`, { headers: { authorization: `Bearer ${token}` } })).status).toBe(200);
  await page.goto(`${s.origin}/settings`);
  await expect(view(page)).toContainText("moi for iPhone");
  await does(page, "app:remove").click();
  await expect(view(page)).not.toContainText("moi for iPhone", { timeout: 5_000 });
  expect((await fetch(`${s.origin}/api/v1/state`, { headers: { authorization: `Bearer ${token}` } })).status).toBe(401);
});

test("signed out, every address leads to the sign-in and back to where it was going", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings`);
  await does(page, "signout").click();
  await expect(title(page)).toHaveText("Welcome back");
  await page.goto(`${s.origin}/server/logs`);
  await expect(title(page)).toHaveText("Welcome back");
  await does(page, "signin").click();
  await expect(page).toHaveURL(`${s.origin}/server/logs`, { timeout: 10_000 });
});

test("the set-up ends in moi, on the page it was made on", async ({ page, context }) => {
  await setUp(page, context, s);
  // no push reaches a test's browser: a computer goes on without, a phone as if it had rung
  if (phone()) await page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => { Object.assign(m.ui.setup, { step: 4, rang: 0.6 }); m.refresh(); })`);
  else await does(page, "setup:later").click();
  await expect(title(page)).toHaveText(phone() ? "It rang" : "You are in");
  await does(page, "setup:done").click();
  await expect(page).toHaveURL(`${s.origin}/`);
  await expect(view(page)).toContainText("Nothing needs you");
  // and it goes on from there, as after a start
  await page.reload();
  await expect(view(page)).toContainText("Nothing needs you");
});

test("a button says at once that it is on its way, and pressed again does nothing twice", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  const asked: string[] = [];
  // a phone far away: every answer takes its time
  await page.route("**/api/act", async (route) => {
    asked.push(route.request().postDataJSON().what);
    await new Promise((ok) => setTimeout(ok, 900));
    await route.fulfill({ json: { ok: true } });
  });
  const restart = view(page).locator('[data-do="restart"]').first();
  await restart.click();
  await view(page).locator('[data-do="restart!"]').click();
  await expect(restart).toHaveAttribute("aria-busy", "true", { timeout: 600 });
  await restart.evaluate((b: HTMLElement) => [1, 2, 3, 4].forEach(() => b.click()));
  await expect(view(page).locator('[data-do="restart!"]')).toHaveCount(0);
  await expect(restart).not.toHaveAttribute("aria-busy", "true", { timeout: 5000 });
  expect(asked).toEqual(["apps restart"]);
  // a page is opened once however often its place is pressed, so one step back leaves it
  const before = await page.evaluate(() => history.length);
  const to = page.locator('[data-go="/server"]').last();
  for (let i = 0; i < 3; i++) await to.dispatchEvent("click");
  await expect(page).toHaveURL(`${s.origin}/server`);
  expect(await page.evaluate(() => history.length)).toBe(before + 1);
});

test("a passkey that is asked for too late is offered as a button", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/server/secrets`);
  await page.evaluate(() => {
    const get = navigator.credentials.get.bind(navigator.credentials);
    let first = true;
    navigator.credentials.get = (o) => (first ? ((first = false), Promise.reject(new DOMException("no gesture", "NotAllowedError"))) : get(o));
  });
  await view(page).locator('[data-do="show"]').first().click();
  await view(page).locator(".sheet").getByRole("button", { name: /^Use / }).click();
  await expect(view(page).locator(".shown")).toBeVisible();
});

test("an app that asks to be let in is still there after signing in", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.evaluate(() => fetch("/api/signout", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" }));
  await page.goto(`${s.origin}/pair?name=A%20program&challenge=${"A".repeat(43)}`);
  await expect(title(page)).toHaveText("Welcome back");
  await does(page, "signin").click();
  await expect(title(page)).toHaveText("Let A program in?");
});

test("the last passkey stays, and a link works once", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings`);
  await expect(view(page)).toContainText("passkey, ");
  await expect(does(page, "passkey:remove")).toHaveCount(0);
  await page.goto(`${s.origin}/setup/used-up`);
  await expect(title(page)).toHaveText("This link no longer works");
});

test("a page stays under its budget, and its first words are there within a second on LTE", async ({ page, context }) => {
  await setUp(page, context, s);
  const cdp = await context.newCDPSession(page);
  let bytes = 0;
  await cdp.send("Network.enable");
  await cdp.send("Network.clearBrowserCache");
  cdp.on("Network.loadingFinished", (e) => void (bytes += e.encodedDataLength));
  await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: 50, downloadThroughput: (12e6 / 8), uploadThroughput: (5e6 / 8) });
  await page.addInitScript(() => sessionStorage.setItem("moi:open", "1"));
  const began = Date.now();
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  const took = Date.now() - began;
  console.log(`first page: ${Math.round(bytes / 1024)} KB, ${took} ms`);
  expect(bytes).toBeLessThan(200 * 1024);
  expect(took).toBeLessThan(process.env.CI ? 2500 : 1500);
});

test.describe("with its service worker", () => {
  test.use({ serviceWorkers: "allow" });
  test("the app opens without a network, and says so", async ({ page, context }) => {
    await setUp(page, context, s);
    await page.goto(`${s.origin}/apps`);
    await expect(title(page)).toBeVisible();
    await page.evaluate(() => navigator.serviceWorker.ready);
    await page.reload();
    await expect(title(page)).toBeVisible();
    s.halt();
    await page.reload();
    await expect(title(page)).toHaveText("moi isn't answering", { timeout: 15_000 });
  });
});

test("turning to Activity keeps the page where it is, and its picture is never half empty", async ({ page, context }) => {
  const s = await Server.start("demo = true\n");
  await setUp(page, context, s);
  await open(context, page, s, "/");
  for (const id of ["mcp-few", "mcp-none"]) {
    await play(page, id);
    await page.waitForTimeout(1800);
    const top = () => page.locator("#stage .view").last().locator("h1").evaluate((e) => Math.round(e.getBoundingClientRect().top));
    const pick = (name: string) => page.locator("#stage .view").last().getByRole("button", { name, exact: true }).click();
    await pick("Sessions");
    await page.waitForTimeout(700);
    const before = await top();
    await pick("Activity");
    await page.waitForTimeout(700);
    expect(Math.abs((await top()) - before), id).toBeLessThan(3);
    expect(await page.locator("#stage .view").last().locator(".art canvas").count()).toBe(10);
  }
  // back and forth, and while sessions end: the picture is always as wide as the page, its prints alike
  const whole = () =>
    page.locator("#stage .view").last().locator(".art").evaluate((art) => {
      const all = [...art.querySelectorAll("canvas")].map((c) => c.getBoundingClientRect()), wide = art.getBoundingClientRect().width;
      const rows = new Map<number, number>();
      for (const b of all) rows.set(Math.round(b.top), (rows.get(Math.round(b.top)) ?? 0) + b.width);
      return { full: [...rows.values()].every((w) => Math.abs(w - wide) < 3), alike: new Set(all.map((b) => Math.round(b.height))).size === 1 };
    });
  await play(page, "mcp-one");
  await page.waitForTimeout(1800);
  for (const name of ["Activity", "Sessions", "Activity", "Sessions"]) {
    await page.locator("#stage .view").last().getByRole("button", { name, exact: true }).click();
    await page.waitForTimeout(120);
    expect(await whole(), name).toEqual({ full: true, alike: true });
  }
  await play(page, "mcp");
  await page.waitForTimeout(1800);
  await page.locator("#stage .view").last().getByRole("button", { name: "End", exact: true }).first().click();
  await page.waitForTimeout(3500);
  expect(await whole()).toEqual({ full: true, alike: true });
});

test("moi opens over all of the window, with the places at the left too", async ({ page, context }) => {
  const s = await Server.start("demo = true\n");
  await setUp(page, context, s);
  await open(context, page, s, "/");
  await play(page, "opens");
  const at = await page.locator(".opening").evaluate((e) => ((b) => [b.left, b.right, b.bottom])(e.getBoundingClientRect()));
  const size = page.viewportSize()!;
  expect(at).toEqual([0, size.width, size.height]);
  await expect(page.locator(".opening")).toHaveCount(0, { timeout: 6000 });
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
});

test("what runs once a night says when, never a share of the day", async ({ page, context }) => {
  const s = await Server.start("demo = true\n");
  await setUp(page, context, s);
  await open(context, page, s, "/");
  await play(page, "backups-new");
  const row = (name: string) => page.locator("#stage .view").last().locator(`[data-k="check-${name}"]`);
  await expect(row("Backup")).toContainText("Today, 03:30");
  await expect(row("Restore test")).toContainText("not yet");
  await expect(row("Restore test")).toContainText("the first on Sunday, 05:30");
  await expect(row("Restore test")).not.toContainText("%");
  await play(page, "devbox-free");
  await expect(page.locator("#stage .view").last()).not.toContainText("of 0");
  await play(page, "adguard-long");
  const cut = await page.locator("#stage .view").last().locator(".addr").evaluateAll((l) => l.filter((e) => e.scrollWidth > e.clientWidth + 1).length);
  expect(cut).toBe(0);
});
