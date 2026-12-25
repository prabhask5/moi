// Every screen of the board, in each of its states, on a phone and a computer, by day and some at
// night, in the board's look-alike fonts and with the board's own story: held to pictures. With Reduce
// Motion each page is at rest from the start; how it moves is held by motion.spec.ts.
import { expect, test, type Page } from "@playwright/test";
import * as board from "./board";
import { App, Server, boardFonts, pin, signedIn, title } from "./helpers";

let s: Server;
test.beforeEach(async ({ page }) => {
  s = await Server.start();
  await boardFonts(page);
  await page.emulateMedia({ reducedMotion: "reduce" });
});
test.afterEach(() => s.stop());

async function shot(page: Page, name: string, path?: string) {
  if (path) await page.goto(s.origin + path);
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(250);
  await expect(page).toHaveScreenshot(`${name}.png`, { fullPage: false });
}
const night = (page: Page, on = true) => page.emulateMedia({ colorScheme: on ? "dark" : "light", reducedMotion: "reduce" });
const answered = { answered: board.NOW };

test("signing in: the first passkey, the sign-in, the grant, the PIN", async ({ page, context }) => {
  await shot(page, "first-passkey", `/setup/${s.setupLink()}`);
  await shot(page, "first-passkey-used", "/setup/none");
  await signedIn(page, context, s);
  pin(s);
  const asked = new URL((await new App(s).signUp()).authorizeUrl());
  await shot(page, "authorize", asked.pathname + asked.search);
  await context.clearCookies();
  await shot(page, "sign-in", "/grants");
  await page.goto(`${s.origin}/pin`);
  for (const k of "1234") await page.click(`[data-key="${k}"]`);
  await shot(page, "pin");
});

test("needs you, empty and with things waiting", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.calls(s);
  await shot(page, "home-empty", "/");
  board.approval(s, "a");
  board.windows(s);
  board.devices(s);
  await shot(page, "home", "/");
  await night(page);
  await shot(page, "home-dark");
});

test("an approval, from the question to its end", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a");
  await shot(page, "approve", "/approve/a");
  await night(page);
  await shot(page, "approve-dark");
  await night(page, false);
  if (test.info().project.name === "phone") {
    await page.click(".answers button[value=deny]");
    await page.fill("#why", "Keep photos, I still share albums from it.");
    await shot(page, "approve-deny");
    await page.click("[data-back]");
  }
  // the sheet, held up while the passkey is asked
  await page.route("**/api/webauthn?*", () => {});
  await page.click(".answers button[value=approve]");
  await page.waitForSelector(".sheet");
  await shot(page, "approve-sheet");
  board.approval(s, "b", { answer: { answer: "approved", ...answered }, job: { state: "running", changes: board.CHANGES.slice(0, 1), ended: null } });
  await shot(page, "approve-applying", "/approve/b");
  board.approval(s, "c", { answer: { answer: "approved", ...answered }, job: {} });
  await shot(page, "approve-done", "/approve/c");
  await night(page);
  await shot(page, "approve-done-dark");
  await night(page, false);
  board.approval(s, "d", { answer: { answer: "denied", reason: "Keep photos, I still share albums from it.", ...answered } });
  await shot(page, "approve-denied", "/approve/d");
  board.approval(s, "e", { answer: { answer: "expired", until: board.NOW - 60 } });
  await shot(page, "approve-expired", "/approve/e");
  board.approval(s, "f", { answer: { answer: "approved", ...answered }, job: { state: "failed", changes: board.CHANGES.slice(0, 1), output: "Cloudflare did not take the DNS record: its token lacks DNS edit" } });
  await shot(page, "approve-stopped", "/approve/f");
});

test("an approval made again, one with a secret, one as root", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a", { plan: { remade: true, was: board.CHANGES, changes: board.CHANGES.slice(0, 2) } });
  await shot(page, "approve-changed", "/approve/a");
  board.approval(s, "b", { plan: { words: ["secret", "set", "cloudflare_api_token"], changes: [], window_lets_through: false, secrets_asked: [{ id: "cloudflare_api_token", subject: "Cloudflare API token" }] }, answer: { why: "a secret is typed on your page" } });
  await shot(page, "approve-secret", "/approve/b");
  board.approval(s, "c", { plan: { words: null, tier: "exec", command: "docker compose -f /opt/apps/photos/compose.yml restart && systemctl status moi", where: "the real server", limit: "10 min", changes: [], window_lets_through: false }, answer: { why: "it runs as root on the real server, outside a root window" } });
  await shot(page, "approve-root", "/approve/c");
});

test("an approval says what its command's questions are answered with", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  const asked = [{ id: "q1", text: "Remove its card from the home page too?", kind: "yes_no", default: "yes", choices: [], answer: "yes", given: false }, { id: "q2", text: "The name photos is kept for a week.\n  If empty: it is gone.\nWhat is it kept as?", kind: "line", default: null, choices: [], answer: "photos-old", given: true }];
  board.approval(s, "a", { plan: { asked, changes: board.CHANGES.slice(0, 1) } });
  await page.goto(`${s.origin}/approve/a`);
  await expect(page.locator("[data-k=q0]")).toContainText("yes · as moi would by itself");
  await expect(page.locator("[data-k=q1]")).toHaveText("The name photos is kept for a week. What is it kept as?photos-old · Claude, laptop's answer");
  await shot(page, "approve-answers");
});

test("grants, a root window, a write window, activity, passkeys", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/grants`);
  await page.click("form[data-end] button");
  await expect(title(page)).toHaveText("Nobody may use moi");
  await shot(page, "grants-empty");
  board.grants(s);
  board.calls(s);
  board.devices(s);
  board.windows(s);
  await shot(page, "write-window", "/grants/claude/writes");
  await shot(page, "activity", "/activity");
  await shot(page, "passkeys", "/passkeys");
  board.root(s);
  await shot(page, "root-window", "/grants/claude/root");
  board.close(s, "w-root");
  await shot(page, "root-window-ended", "/grants/claude/root");
  await shot(page, "grants", "/grants");
  await night(page);
  await shot(page, "grants-dark");
});

test("moi not answering", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  await page.route("**/passkeys", (r) => r.abort());
  await page.clock.install();
  await page.locator('.tabs a[href="/passkeys"], .rail .to[href="/passkeys"]').filter({ visible: true }).click();
  await expect(title(page)).toHaveText("moi isn't answering");
  await expect(page).toHaveScreenshot("offline.png", { mask: [page.locator(".row .g")] });
});
