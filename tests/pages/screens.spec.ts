// Every screen of the board's Screens page, in each of its states, light and dark, on a phone and a
// computer, in the board's look-alike fonts: held to pictures, and kept for comparing with the board.
import { expect, test, type Page } from "@playwright/test";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Server, boardFonts, passkey, signedIn, sql, waiting } from "./helpers";

let s: Server;
test.beforeEach(async ({ page }) => {
  s = await Server.start();
  await boardFonts(page);
});
test.afterEach(async ({}, info) => {
  s.stop();
  const out: string[] = [];
  for (const name of shots) {
    const path = info.snapshotPath(name);
    let b = "";
    try { b = readFileSync(path).toString("base64"); } catch { continue; }
    const key = `${name.replace(".png", "")}-${info.project.name}-linux.png`;
    for (let i = 0; i < b.length; i += 8000) out.push(`DUMP ${key} ${i} ${b.slice(i, i + 8000)}`);
  }
  shots.length = 0;
  throw new Error(out.join("\n"));
});

const shots: string[] = [];
async function shot(page: Page, name: string) {
  shots.push(`${name}.png`);
  await page.waitForTimeout(1600);
  await expect(page).toHaveScreenshot(`${name}.png`, { fullPage: false });
}

test("signing in: the first passkey, the grant page, the sign-in", async ({ page, context }) => {
  await passkey(context, page);
  const code = s.setupLink();
  await page.goto(`${s.origin}/setup/${code}`);
  await shot(page, "first-passkey");
  await page.click("[data-register]");
  await page.waitForURL(`${s.origin}/`);
  await context.clearCookies();
  await page.goto(`${s.origin}/grants`);
  await shot(page, "sign-in");
});

test("needs you, empty and with things waiting", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await shot(page, "home-empty");
  for (const c of ["status", "log"]) await app.call("moi_read", { command: c });
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.check("input[name=window][value='4']", { force: true });
  await page.click("button[value=approve]");
  await page.waitForSelector(".stamp");
  await waiting(app, "data forget /etc/dokploy");
  await page.goto(`${s.origin}/`);
  await shot(page, "home");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "home-dark");
});

test("an approval: waiting, a secret, the sheet, applying, done", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await shot(page, "approve");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "approve-dark");
  await page.emulateMedia({ colorScheme: "light" });
  // the sheet, held up while the passkey is asked
  await page.route("**/api/webauthn?*", async (r) => {
    await new Promise((ok) => setTimeout(ok, 2500));
    await r.continue();
  });
  await page.click("button[value=approve]");
  await page.waitForTimeout(700);
  await expect(page).toHaveScreenshot("approve-sheet.png");
  await page.unroute("**/api/webauthn?*");
  // applying: the server says one change of three is done
  await page.route("**/api/approve/*", (r) => r.fulfill({ json: { ok: true, state: "applying", done: 1, total: 3 } }));
  await page.waitForSelector(".chip.p >> text=applying");
  await expect(page).toHaveScreenshot("approve-applying.png");
  await page.unroute("**/api/approve/*");
  await page.goto(`${s.origin}/approve/${id}`);
  await shot(page, "approve-done");
  const secret = await waiting(app, "secret set cloudflare_api_token");
  await page.goto(`${s.origin}/approve/${secret}`);
  await shot(page, "approve-secret");
});

test("an approval denied, run out, and made again", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const denied = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${denied}`);
  await page.click("button[value=deny]");
  await page.fill("textarea[name=reason]", "Keep it, I still use it.");
  await page.click("button[value=deny]");
  await page.waitForSelector(".stamp.b");
  await shot(page, "approve-denied");
  const old = await waiting(app, "ssh down");
  sql(s, `UPDATE mcp_approvals SET until = made - 1 WHERE id = '${old}'`);
  await page.goto(`${s.origin}/approve/${old}`);
  await shot(page, "approve-expired");
  // the server changes between the plan and the yes
  const changed = await waiting(app, "data forget /etc/dokploy");
  const file = join(s.overlay, "etc/moi/moi.toml");
  writeFileSync(file, readFileSync(file, "utf8").replace('"/etc/dokploy",', ""));
  appendFileSync(file, "");
  await page.goto(`${s.origin}/approve/${changed}`);
  await page.click("button[value=approve]");
  await page.waitForTimeout(2000);
  await page.goto(`${s.origin}/approve/${changed}`);
  await shot(page, "approve-changed");
});

test("grants, a root window, a write window, activity, passkeys", async ({ page, context }) => {
  const app = await signedIn(page, context, s, "exec");
  await page.goto(`${s.origin}/grants`);
  await shot(page, "grants");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot(page, "grants-dark");
  await page.emulateMedia({ colorScheme: "light" });
  await page.click("form[data-passkey^=root] button");
  await page.waitForURL(/\/root$/);
  for (const c of ["uptime", "df -h /", "systemctl is-active moi"]) await app.call("moi_exec", { command: c, seconds: 5 });
  await page.reload();
  await shot(page, "root-window");
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.check("input[name=window][value='4']", { force: true });
  await page.click("button[value=approve]");
  await page.waitForSelector(".stamp");
  const grant = page.url();
  void grant;
  await page.goto(`${s.origin}/grants`);
  await page.click("a[href$='/writes']");
  await page.waitForURL(/\/writes$/);
  await shot(page, "write-window");
  await page.goto(`${s.origin}/activity`);
  await shot(page, "activity");
  await page.goto(`${s.origin}/passkeys`);
  await shot(page, "passkeys");
});

test("moi not answering", async ({ page, context }) => {
  await page.clock.install();
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await page.route(`${s.origin}/`, (r) => r.abort());
  for (let i = 0; i < 30 && (await page.locator("main h1").textContent()) !== "moi isn't answering"; i++) await page.clock.runFor(1_000);
  await page.clock.pauseAt(new Date(Date.now() + 60_000));
  await expect(page).toHaveScreenshot("offline.png", { mask: [page.locator(".q.sm")] });
});
