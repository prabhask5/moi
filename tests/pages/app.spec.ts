// The app on a server: what a person does with it, end to end, with a real passcode, a real MCP
// client, and moi's own state behind it. How each page looks and moves is `approved.spec.ts` and
// `demo.spec.ts`. ARCHITECTURE.md § The app.
import { expect, test, type Page } from "@playwright/test";
import { open, play, troubles } from "./demo";
import { Server, deny, setUp, signedIn, sql, title, types, view, waiting } from "./helpers";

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

test("Demo mode in Settings leads from the server into the demo", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings`);
  await does(page, "demo").click();
  await page.waitForURL(`${s.origin}/demo`);
  await expect(page.locator(".demo-sign")).toBeVisible();
});

test("a page that is left while it asks for the passcode takes its question with it", async ({ page }) => {
  const s = await Server.start("demo = true\n");
  try {
    await page.addInitScript(() => (sessionStorage.setItem("moi/demo:open", "1"), sessionStorage.setItem("moi/demo:dot", "1")));
    await page.goto(`${s.origin}/demo/`);
    await expect(title(page)).toBeVisible();
    const terminal = page.locator('[data-go="/terminal"]:visible'), asked = view(page).locator(".over-page .asks");
    for (const _ of [1, 2]) {
      await terminal.click();
      await expect(asked).toBeVisible();
      await page.goBack();
      await expect(asked).toHaveCount(0);
      // what is typed now is meant for nobody
      await page.keyboard.type("402711");
      await page.waitForTimeout(1500);
      await expect(view(page).locator(".screen")).toHaveCount(0);
      expect(new URL(page.url()).pathname).toBe("/demo/");
    }
    // a button that asked can be pressed again on the way back to its page
    await page.goto(`${s.origin}/demo/mcp-sessions/laptop/writes`);
    await does(page, "more").click();
    await expect(asked).toBeVisible();
    await page.goBack();
    await expect(asked).toHaveCount(0);
    await page.goForward();
    await page.waitForTimeout(400);
    await expect(does(page, "more")).not.toHaveAttribute("aria-busy", "true");
    await does(page, "more").click();
    await expect(asked).toBeVisible();
  } finally {
    await s.stop();
  }
});

test("a place in the rail never takes over the waiting of the button that stood there", async ({ page }) => {
  test.skip(phone(), "a phone has no rail");
  const s = await Server.start("demo = true\n");
  try {
    await page.addInitScript(() => (sessionStorage.setItem("moi/demo:open", "1"), sessionStorage.setItem("moi/demo:dot", "1")));
    await page.goto(`${s.origin}/demo/mcp-sessions`);
    const settings = page.locator('#rail [data-go="/settings"]');
    await expect(settings).toBeVisible();
    // as it is when a row of the rail goes while one of its buttons is on its way
    await settings.evaluate((b) => b.setAttribute("aria-busy", "true"));
    await view(page).locator('[data-choice="mcp"] button').last().click();
    await expect(settings).not.toHaveAttribute("aria-busy", "true");
  } finally {
    await s.stop();
  }
});

test("a first passcode, then moi opens, and every page draws what this server has", async ({ page, context }) => {
  const wrong = troubles(page);
  await setUp(page, context, s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  for (const at of ["/apps", "/mcp-sessions", "/server", "/server/metrics", "/server/backups", "/server/adguard", "/server/secrets", "/server/logs", "/server/devbox", "/settings", "/settings/passcode", "/settings/devices", "/settings/tokens", "/settings/notifications", "/settings/links", "/settings/about"]) {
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
  const app = await page.evaluate(async () => (await (await fetch("/api/v1/state")).json()).apps[0]);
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
    return [await (await fetch("/api/v1/state")).json(), JSON.parse(JSON.stringify(fresh()))];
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
/** The time, which the demo has a clock of its own for, and the links that are open, for other apps: moi's own
 * page has the one link. */
const MORE = new Set(["state.now", "state.settings.links"]);

test("a port to open waits, and the user's passcode approves it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "firewall open 8443");
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("1 thing needs you");
  await expect(page.locator(phone() ? ".tabs em" : "#rail [aria-current] em")).toHaveText("1");
  await view(page).locator(`[data-go="/approve/${id}"]`).click();
  await expect(page).toHaveURL(`${s.origin}/approve/${id}`);
  await expect(title(page)).toHaveText("Open port 8443 in the firewall?");
  await expect(view(page)).toContainText("left to answer");
  await expect(does(page, "approve")).toHaveText("Approve");
  // one print for each change, white: nothing is made yet
  const planned = await prints(page);
  expect(planned.length).toBeGreaterThan(0);
  for (const p of planned) expect(p).toMatch(/ p[abc]$/);
  await does(page, "approve").click();
  await types(page);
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
  await types(page);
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

test("a root window opens with the passcode, shows each command as it comes, and ends", async ({ page, context }) => {
  const app = await signedIn(page, context, s, "exec");
  await page.goto(`${s.origin}/mcp-sessions`);
  await does(page, "root").click();
  await types(page);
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
  await page.route("**/api/v1/act", async (route) => {
    const body = JSON.parse(route.request().postData()!);
    body.about.shown = "another";
    await route.continue({ postData: JSON.stringify(body) });
  });
  await does(page, "approve").click();
  await types(page);
  await expect(page.locator(".say.bad")).toBeVisible();
  expect((await app.call("moi_wait", { id, seconds: 1 })).structuredContent.state).not.toBe("done");
});

test("a secret is shown for a moment after the passcode, and replaced", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/server/secrets`);
  await view(page).locator('[data-do="show"][data-on="kuma_password"]').first().click();
  await types(page);
  await expect(view(page)).toContainText("FAKE", { timeout: 10_000 });
  await page.goto(`${s.origin}/server/logs`);
  await expect(view(page)).not.toContainText("FAKE");
  await expect(view(page)).toContainText(/kuma_password|Uptime Kuma/);
});

test("an app is restarted from its card, and the log says who did it", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await view(page).locator('[data-k="app-bookorbit"]').getByRole("button", { name: "Restart" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Restart it" }).click();
  await expect.poll(() => s.moi("log"), { timeout: 15_000 }).toContain("moi apps changed app BookOrbit");
  expect(s.moi("log")).toContain(phone() ? "you, iPhone" : "you, Mac");
  await page.goto(`${s.origin}/server/logs`);
  await expect(view(page)).toContainText("BookOrbit");
});

test("the server not answering is said, what was there stays in gray, and all of it comes back", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toBeVisible();
  const was = await title(page).innerText();
  s.halt();
  await expect(page.locator(".say")).toContainText("Your server isn’t answering.", { timeout: 15_000 });
  await expect(page.locator("html")).toHaveClass(/away/);
  await expect(title(page)).toHaveText(was);
  await expect(page.locator(".chip.off")).toContainText("Not answering");
  // what needs the server is gray and does nothing, now and later
  const restart = view(page).locator('[data-do="restart"]').first();
  await expect(restart).toHaveAttribute("aria-disabled", "true");
  await restart.click({ force: true });
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await s.go();
  await expect(page.locator(".say.good")).toContainText("Back online.", { timeout: 35_000 });
  await expect(page.locator("html")).not.toHaveClass(/away/);
  expect(s.moi("log")).not.toContain("moi apps changed app");
});

test("what moi asks for is said at once where moi has stopped, and Terminal is offered", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.route("**/api/v1/{state,live}", (r) => r.fulfill({ status: 503, contentType: "application/json", body: '{"error":{"code":"stopped","message":"moi has stopped."}}' }));
  await page.goto(`${s.origin}/apps`);
  await expect(title(page)).toHaveText("moi has stopped");
  await page.unroute("**/api/v1/{state,live}");
  await expect(title(page)).not.toHaveText("moi has stopped", { timeout: 15_000 });
});

test("what runs in no container has no Restart and no Stop, and says where it runs", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/apps`);
  const state = await page.evaluate(async () => (await fetch("/api/v1/state")).json());
  const [here, there] = state.apps;
  Object.assign(here, { containers: 0, memory: null, cpu: null, state: "up", work: null });
  Object.assign(there, { containers: 0, memory: null, cpu: null, state: "up", work: null, address: "code.example.com" });
  state.devbox = { ...state.devbox, names: ["code.example.com"] };
  await page.route("**/api/v1/state", (r) => r.fulfill({ json: state }));
  await page.route("**/api/v1/live", (r) => r.fulfill({ contentType: "text/event-stream", body: `event: change\ndata: ${JSON.stringify({ names: ["state"], state })}\n\n` }));
  await page.goto(`${s.origin}/apps`);
  const card = (a: { id: string }) => view(page).locator(`[data-k="app-${a.id}"]`);
  await expect(card(here)).toContainText("Runs on the server itself.");
  await expect(card(here).getByRole("button")).toHaveCount(0);
  await expect(card(there)).toContainText("Runs in devbox.");
  await card(there).getByRole("button", { name: "Open devbox" }).click();
  await expect(page).toHaveURL(/\/server\/devbox$/);
  await page.goto(`${s.origin}/apps/${here.id}`);
  await expect(view(page)).toContainText("on the server itself");
  for (const name of ["Restart", "Stop"]) await expect(view(page).getByRole("button", { name, exact: true })).toHaveCount(0);
});

test("a token of Settings opens the API from anywhere, shown once, until it is stopped", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings/tokens`);
  await page.locator("#new-token").fill("Morning script");
  await does(page, "token:make").click();
  await types(page);
  const token = await view(page).locator('[data-on="token"] span').innerText();
  expect(token).toMatch(/^moi_\S{40,}$/);
  await expect(view(page).locator('[data-on="address"]')).toContainText(s.origin);
  // one whose beginning moi never wrote down: to stop it leaves the new one where it stands
  sql(s, "INSERT INTO app_tokens (id, name, hash, made) VALUES ('older', 'Older script', 'x', 1)");
  const older = view(page).locator('[data-k="token-older"]');
  await expect(older).toContainText("Never used", { timeout: 20_000 });
  await expect(older).not.toContainText("…");
  await older.getByRole("button", { name: "Stop it" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Stop it" }).click();
  await expect(older).toHaveCount(0);
  await expect(view(page).locator('[data-on="token"]')).toContainText(token);
  const as = (path: string) => fetch(`${s.origin}/api/v1/${path}`, { headers: { authorization: `Bearer ${token}` } });
  expect((await as("state")).status).toBe(200);
  await page.goto(`${s.origin}/settings/tokens`);
  await expect(view(page)).toContainText("Morning script");
  await expect(view(page)).not.toContainText(token);
  await does(page, "token:stop").click();
  await expect(page.getByRole("dialog")).toContainText("Whatever uses it is shut out at once.");
  await page.getByRole("dialog").getByRole("button", { name: "Stop it" }).click();
  await expect(view(page)).not.toContainText("Morning script", { timeout: 5_000 });
  expect((await as("state")).status).toBe(401);
});

test("signed out, this device keeps nothing, and every address leads to the passcode and back to where it was going", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/settings/devices`);
  await does(page, "signout").click();
  await expect(page.getByRole("dialog")).toContainText("Sign out here?");
  await page.getByRole("dialog").getByRole("button", { name: "Stay" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await does(page, "signout").click();
  await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
  await expect(page.locator(".gate-pad .digits")).toBeVisible();
  const kept = await page.evaluate(() => Object.keys(localStorage));
  expect(kept.filter((k) => /state|lock|seen/.test(k))).toEqual([]);
  await page.goto(`${s.origin}/server/logs`);
  await expect(page.locator(".gate-pad .digits")).toBeVisible();
  await types(page);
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
  await page.route("**/api/v1/act", async (route) => {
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

/** Whether something that is on its way moves for as long as it takes, or a window waits for an answer. */
const waits = () => {
  const goesOn = (a: Animation) => a.playState === "running" && a.effect!.getComputedTiming().iterations === Infinity;
  const seen = (e: Element) => e.getClientRects().length > 0 && (e.matches(".over-page") || e.getAnimations({ subtree: true }).some(goesOn));
  // what came to nothing has said so: nobody waits any more
  if (document.querySelector(".say.bad")) return true;
  return [...document.querySelectorAll("[aria-busy='true'], .going, .coming, .checking, .over-page, .work, .progress")].some(seen);
};

test("no button waits in silence, however long the server takes", async ({ page, context }) => {
  test.setTimeout(240_000);
  const app = await signedIn(page, context, s);
  void app;
  let slow = 0, pressed = "";
  const answers: string[] = [];
  await page.route("**/api/v1/{act,challenge*,push,signout,instance}", async (route) => {
    if (slow) await new Promise((ok) => setTimeout(ok, slow));
    if (route.request().url().endsWith("/act")) answers.push(route.request().postDataJSON().what);
    await route.fallback();
  });
  // what only asks in a window, or is this device's own and done at once
  const quiet = /^(shut|night|signout.*|change|terminal|copy.*|hide|demo|setup.*|grant:level|undeny|denying|broke:again|reload|again|save)$/;
  const pages = ["/", "/apps", "/apps/bookorbit", "/apps/jellyfin", "/server/backups", "/server/logs", "/server/devbox", "/server/secrets", "/mcp-sessions", "/settings/tokens", "/settings/devices", "/settings/notifications", "/settings/links", "/settings/passcode"];
  const silent: string[] = [], tried: string[] = [];
  for (const at of pages) {
    slow = 0;
    await page.goto(`${s.origin}${at}`);
    await expect(title(page)).toBeVisible();
    await page.waitForTimeout(700);
    const verbs = await view(page).locator("button[data-do]:visible").evaluateAll((all) => [...new Set(all.map((b) => (b as HTMLElement).dataset.do!))]);
    for (const verb of verbs.filter((v) => !quiet.test(v))) {
      slow = 0;
      await page.goto(`${s.origin}${at}`);
      const b = view(page).locator(`button[data-do="${verb}"]:visible`).first();
      await expect(b).toBeVisible();
      await b.scrollIntoViewIfNeeded();
      slow = 1600;
      tried.push((pressed = `${at} ${verb}`));
      await b.click();
      // a question before it is answered with its yes
      const yes = view(page).locator(`.over-page [data-do$="!"], .over-page [data-do^="mute:"]`).first();
      await page.waitForTimeout(300);
      if (await yes.count()) await yes.click();
      else if (await view(page).locator(".over-page .pad-keys").count()) await types(page);
      await page.waitForTimeout(500);
      const until = Date.now() + 600;
      while (Date.now() < until) {
        if (!(await page.evaluate(waits).catch(() => true))) {
          silent.push(pressed);
          break;
        }
        await page.waitForTimeout(80);
      }
    }
  }
  // signed out, the page that asks is there at once: nobody waits for the server to say it again
  slow = 0;
  await page.goto(`${s.origin}/settings/devices`);
  await does(page, "signout").click();
  slow = 4000;
  await does(page, "signout!").click();
  await expect(view(page).locator(".pad-keys")).toBeVisible({ timeout: 1500 });
  if (process.env.SAYS) console.log(tried.join("\n"));
  expect(tried.length).toBeGreaterThan(10);
  expect(silent, answers.join(", ")).toEqual([]);
});

test("what is at work can't be pressed again, nor what is in its way", async ({ page, context }) => {
  test.setTimeout(240_000);
  await signedIn(page, context, s);
  let slow = 0, sent: string[] = [];
  await page.route("**/api/v1/{act,challenge*,push,signout,rang}", async (route) => {
    if (slow && !route.request().url().includes("challenge")) {
      sent.push(route.request().url().endsWith("/act") ? route.request().postDataJSON().what : route.request().url().split("/").pop()!);
      await new Promise((ok) => setTimeout(ok, slow));
      // it is only about how often it is asked for: nothing is done
      return route.fulfill({ json: { ok: true } }).catch(() => {});
    }
    await route.fallback();
  });
  /** A finger that goes on and on, wherever the button is now. */
  const hammer = (verb: string) =>
    page.evaluate(async (verb) => {
      for (let i = 0; i < 12; i++) {
        for (const b of document.querySelectorAll<HTMLElement>(`#stage > .view:not([inert]) button[data-do="${verb}"]`)) b.click();
        await new Promise((ok) => setTimeout(ok, 60));
      }
    }, verb);
  const quiet = /^(shut|night|signout.*|change|terminal|copy.*|hide|demo|setup.*|grant:level|undeny|denying|broke:again|reload|again|save|lock)$/;
  const pages = ["/", "/apps", "/apps/bookorbit", "/apps/jellyfin", "/server/backups", "/server/logs", "/server/devbox", "/server/secrets", "/mcp-sessions", "/settings/tokens", "/settings/devices", "/settings/notifications", "/settings/links"];
  const often: string[] = [], free: string[] = [];
  let tried = 0;
  for (const at of pages) {
    slow = 0;
    await page.goto(`${s.origin}${at}`);
    await expect(title(page)).toBeVisible();
    await page.waitForTimeout(700);
    const verbs = await view(page).locator("button[data-do]:visible").evaluateAll((all) => [...new Set(all.map((b) => (b as HTMLElement).dataset.do!))]);
    for (const verb of verbs.filter((v) => !quiet.test(v))) {
      slow = 0;
      await page.goto(`${s.origin}${at}`);
      const b = view(page).locator(`button[data-do="${verb}"]:visible`).first();
      await expect(b).toBeVisible();
      await b.scrollIntoViewIfNeeded();
      const on = await b.getAttribute("data-on");
      sent = [];
      slow = 2500;
      await b.click();
      const yes = view(page).locator(`.over-page [data-do$="!"], .over-page [data-do^="mute:"]`).first();
      await page.waitForTimeout(400);
      if (await yes.count()) await yes.click();
      else if (await view(page).locator(".over-page .pad-keys").count()) await types(page);
      await page.waitForTimeout(400);
      if (!sent.length) continue;
      tried++;
      await hammer(verb);
      if (sent.length !== 1) often.push(`${at} ${verb}: ${sent.join(", ")}`);
      // it says so too, to who sees it and to who hears it
      const still = view(page).locator(`button[data-do="${verb}"]${on ? `[data-on="${on}"]` : ""}:visible`).first();
      if ((await still.count()) && (await still.getAttribute("aria-disabled")) !== "true") free.push(`${at} ${verb}`);
    }
  }
  expect(tried).toBeGreaterThan(8);
  expect(often).toEqual([]);
  expect(free).toEqual([]);
  // what another device asked for holds this one's buttons too: an app is updated or restarted, not both
  slow = 0;
  await page.goto(`${s.origin}/apps/bookorbit`);
  await expect(title(page)).toBeVisible();
  await page.waitForTimeout(700);
  const says = (doing: string[]) => page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => m.take({ ...m.data(), doing: ${JSON.stringify(doing)} }))`);
  await says(["updates now:bookorbit"]);
  for (const verb of ["restart", "stop"]) await expect(does(page, verb)).toHaveAttribute("aria-disabled", "true");
  await does(page, "restart").click({ force: true });
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(does(page, "unwatch")).not.toHaveAttribute("aria-disabled", "true");
  await says(["updates now:jellyfin"]);
  await expect(does(page, "restart")).not.toHaveAttribute("aria-disabled", "true");
});

test("a context link that is made or ended moves where it was pressed, until it is done", async ({ page, context }) => {
  await signedIn(page, context, s);
  let turn = 1_000_000;
  await page.route("**/api/v1/act", async (route) => {
    await new Promise((ok) => setTimeout(ok, 2500));
    const makes = route.request().postDataJSON().what === "context share";
    await route.fulfill({ json: makes ? { ok: true, link: "https://example.com/x", id: "abc" } : { ok: true, turn: ++turn } });
  });
  const now = Math.floor(Date.now() / 1000), one = { id: "abc", address: "https://moi.example.com/context/abc", made: now, until: now + 3000, read: 0 };
  /** The server's word: how the link stands. */
  const says = (link: object, t: number) =>
    page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => m.take({ ...m.data(), settings: { ...m.data().settings, link: ${JSON.stringify(link)} } }, ${t}))`);
  /** What was pressed moves, at every look for so long. */
  const moves = async (b: ReturnType<Page["locator"]>, ms: number) => {
    await page.waitForTimeout(300);
    for (const until = Date.now() + ms; Date.now() < until; await page.waitForTimeout(150))
      expect(await b.evaluate((e) => e.getAnimations({ subtree: true }).some((a) => a.playState === "running" && a.effect!.getComputedTiming().iterations === Infinity))).toBe(true);
  };
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  const link = page.locator('[data-do="link"]:visible').first(), end = page.locator(".say .do");
  await link.click();
  await moves(link, 1900);
  await expect(end).toHaveText("End it", { timeout: 6000 });
  await end.click();
  // answered after two and a half seconds, and only then does the page hear that it is over
  await moves(end, 3200);
  await says({ ...one, until: 1 }, turn);
  await expect(page.locator(".say")).toContainText("Ended.");
  await page.goto(`${s.origin}/settings/links`);
  await expect(title(page)).toBeVisible();
  await page.waitForTimeout(700);
  await says(one, 1);
  const revoke = does(page, "link:revoke"), name = view(page).locator(".row .grow > b").first();
  const struck = () => name.evaluate((e) => getComputedStyle(e).backgroundSize);
  expect(await struck()).toMatch(/^0(%|px) /);
  await revoke.click();
  await moves(revoke, 3200);
  expect(await struck()).toMatch(/^100% /);
  await says({ ...one, until: 1 }, turn);
  await expect(revoke).toHaveCount(0);
  // another address: the old one is struck through until the new one is there
  const anew = does(page, "link:new"), address = view(page).locator('[data-k="address"]');
  await anew.click();
  await does(page, "link:new!").click();
  await page.waitForTimeout(300);
  await moves(anew, 2800);
  await expect(address).toHaveCSS("text-decoration-line", "line-through");
  await says({ ...one, address: "https://moi.example.com/context/new", until: null }, turn);
  await expect(address).toContainText("/context/new");
  await expect(page.locator(".say").last()).toContainText("A new address.");
});

test("Try now stays for as long as the server does not answer", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toBeVisible();
  let away = true;
  await page.route("**/api/v1/**", async (route) => {
    if (!away) return route.fallback();
    await new Promise((ok) => setTimeout(ok, 700));
    await route.abort();
  });
  const said = page.locator(".say"), tries = page.locator(".say .do");
  await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "server.js")).then((m) => m.again())`);
  await expect(said).toContainText("answering", { timeout: 15_000 });
  await tries.click();
  await page.waitForTimeout(300);
  await expect(tries).toHaveAttribute("aria-busy", "true");
  await expect(tries).not.toHaveAttribute("aria-busy", "true", { timeout: 5000 });
  await expect(tries).toHaveText("Try now");
  away = false;
  await tries.click();
  await expect(said.last()).toContainText("Back online.");
});

test("a button is at work until the page has what it did, on whichever device it was pressed", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/apps/bookorbit`);
  const stop = does(page, "stop"), restart = does(page, "restart");
  await expect(stop).toBeVisible();
  // the stream's own first state is there, and would end what is said below
  await page.waitForTimeout(700);
  /** The server's word, as its stream brings it. */
  const says = (doing: string[], turn: number) =>
    page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => m.take({ ...m.data(), doing: ${JSON.stringify(doing)} }, ${turn}))`);
  const wrong = () => page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => m.trouble("Docker did not stop it.", "apps stop:bookorbit"))`);
  // another device pressed it
  await says(["apps restart:bookorbit"], 1);
  await expect(restart).toHaveAttribute("aria-busy", "true");
  await says([], 1);
  await expect(restart).not.toHaveAttribute("aria-busy", "true");
  // the answer is there at once, and what it did only later
  await page.route("**/api/v1/act", (route) => route.fulfill({ json: { ok: true, turn: 1_000_000 } }));
  for (const works of [true, false]) {
    await stop.click();
    await does(page, "stop!").click();
    await page.waitForTimeout(2500);
    await expect(stop).toHaveAttribute("aria-busy", "true");
    await says(["apps stop:bookorbit"], 1_000_000);
    await page.waitForTimeout(400);
    await expect(stop).toHaveAttribute("aria-busy", "true");
    await expect(page.locator(".say")).toHaveCount(0);
    // what failed after its answer is told, and nothing says that it is done
    if (!works) await wrong();
    await says([], 1_000_001);
    await expect(stop).not.toHaveAttribute("aria-busy", "true");
    await expect(page.locator(".say")).toContainText(works ? "is off." : "Docker did not stop it.");
    if (works) await expect(page.locator(".say")).toHaveCount(0, { timeout: 8000 });
    // the server counts anew after the first round
    await page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => m.take(m.data(), 1))`);
  }
});

test("a stream that is refused is not asked for again and again", async ({ page, context }) => {
  await setUp(page, context, s);
  const asked: string[] = [];
  await page.route("**/api/v1/{live,state}", async (route) => {
    asked.push(new URL(route.request().url()).pathname.split("/").at(-1)!);
    if (route.request().url().endsWith("/live")) return route.fulfill({ status: 200, contentType: "text/event-stream", body: "retry: 15000\n\n" });
    await route.fallback();
  });
  await page.goto(`${s.origin}/`);
  await page.waitForTimeout(6000);
  // at first, then after 1, 2 and 4 seconds: each time the state, so the page goes on
  expect(asked.filter((a) => a === "live").length).toBeLessThanOrEqual(5);
  expect(asked.length).toBeLessThanOrEqual(11);
  await expect(view(page)).toContainText("Nothing needs you");
});

test("a passkey that is asked for too late is asked for again by the next tap", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.goto(`${s.origin}/server/secrets`);
  await page.evaluate(() => {
    const get = navigator.credentials.get.bind(navigator.credentials);
    let first = true;
    navigator.credentials.get = (o) => (first ? ((first = false), Promise.reject(new DOMException("no gesture", "NotAllowedError"))) : get(o));
  });
  await view(page).locator('[data-do="show"]').first().click();
  const use = view(page).locator(".sheet").getByRole("button", { name: "Use a passkey" });
  await use.click();
  await expect(view(page).locator(".sheet .tells")).toHaveText("Once more, please.");
  await use.click();
  await expect(view(page).locator(".shown")).toBeVisible();
});

test("a used link says so", async ({ page }) => {
  await page.goto(`${s.origin}/setup/used-up`);
  await expect(title(page)).toHaveText("This link no longer works");
  await expect(view(page)).toContainText("moi app passcode");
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
  test("the app opens with no signal, as it was last, and where nothing was yet it says so", async ({ page, context }) => {
    await setUp(page, context, s);
    await page.goto(`${s.origin}/apps`);
    await expect(title(page)).toBeVisible();
    const was = await title(page).innerText();
    await page.evaluate(() => navigator.serviceWorker.ready);
    await page.reload();
    await expect(title(page)).toBeVisible();
    s.halt();
    await page.reload();
    await expect(title(page)).toHaveText(was, { timeout: 15_000 });
    await expect(page.locator("html")).toHaveClass(/away/);
    await page.evaluate(() => localStorage.removeItem("moi:state"));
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

test("while moi opens there is nothing else: no empty rail before the television, no sign over it", async ({ browser }) => {
  const s = await Server.start("demo = true\n"), phone = test.info().project.name === "phone";
  const context = await browser.newContext({ viewport: phone ? { width: 402, height: 874 } : { width: 1440, height: 900 } });
  const page = await context.newPage();
  try {
    // what is drawn at each frame, from the first one on
    await page.addInitScript(() => {
      const seen = ((window as unknown as { seen: string[] }).seen = [] as string[]);
      const look = () => {
        const there = (q: string) => !!document.querySelector(q)?.getClientRects().length, tv = there(".opening");
        if (document.body && !document.documentElement.classList.contains("ready") && there("#rail")) seen.push("an empty rail");
        if (tv && there(".demo-sign")) seen.push("a sign over the television");
        if (tv && !seen.includes("television")) seen.push("television");
        requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    });
    await page.goto(`${s.origin}/demo/`);
    await expect(page.locator(".demo-sign")).toBeVisible({ timeout: 15000 });
    expect(await page.evaluate(() => (window as unknown as { seen: string[] }).seen)).toEqual(["television"]);
  } finally {
    await context.close();
    await s.stop();
  }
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

test("the context link opens with no sign-in, and closed it says so, script or none", async ({ browser, page }) => {
  // whoever has the link is no browser of the user's
  const link = s.moi("context", "share").split("\n")[0];
  const { pathname, search } = new URL(link), at = `${s.origin}${pathname}${search}`;
  expect(search).toMatch(/^\?v=\d+$/);
  const words = await (await fetch(at)).text();
  expect(words).toMatch(/^# Server context: atlas/);
  expect((await page.goto(at))!.headers()["content-type"]).toBe("text/plain; charset=utf-8");
  expect(s.moi("context", "share", "--revoke")).toContain("the context link is closed");

  const wrong: string[] = [];
  page.on("pageerror", (e) => wrong.push(e.message));
  page.on("console", (m) => m.type() === "error" && !/404/.test(m.text()) && wrong.push(m.text()));
  expect((await page.goto(at))!.status()).toBe(404);
  await expect(page.getByRole("heading", { name: "This link is closed" })).toBeVisible();
  await expect(page.locator(".art canvas")).toBeVisible();
  // the tunnel is drawn, in both lights
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await expect.poll(() => page.evaluate(() => {
      const c = document.querySelector<HTMLCanvasElement>(".art canvas")!;
      return c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data.filter((v, i) => i % 4 === 3 && v > 0).length;
    })).toBeGreaterThan(1000);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await expect(page.getByRole("link", { name: "Open moi" })).toHaveAttribute("href", "/settings/links");
  expect(wrong).toEqual([]);

  const plain = await browser.newContext({ javaScriptEnabled: false });
  const bare = await plain.newPage();
  await bare.goto(at);
  await expect(bare.getByText("send you the link it copies")).toBeVisible();
  await plain.close();
});
