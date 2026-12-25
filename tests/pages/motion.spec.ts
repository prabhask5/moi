// How the prints move: nothing at rest, each motion only when something happened, each ending where the
// page rests, and none of it slow. Read from the canvases themselves, on a clock the test turns.
import { expect, test, type Page } from "@playwright/test";
import * as board from "./board";
import { Server, prints, signedIn, title } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

declare const moiPrints: { moving: number };
/** A picture of every large print, as a string that differs when one dot does. */
const seen = (page: Page) => page.evaluate(() => [...document.querySelectorAll<HTMLCanvasElement>("#main>.series>canvas")].filter((c) => c.clientWidth).map((c) => c.toDataURL()));
const moving = (page: Page) => page.evaluate(() => moiPrints.moving);
/** The part of a print that has ink at all, 0 to 1. */
const covered = (page: Page, i = 0) =>
  page.evaluate((n) => {
    const c = document.querySelectorAll<HTMLCanvasElement>("#main>.series>canvas")[n], d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let on = 0;
    for (let k = 3; k < d.length; k += 4) on += d[k] > 20 ? 1 : 0;
    return on / (d.length / 4);
  }, i);

async function story(page: Page, context: Parameters<typeof signedIn>[1]) {
  await page.clock.install();
  await signedIn(page, context, s);
  board.grants(s);
  board.calls(s);
  board.approval(s, "a");
}

test("a page's prints develop out of even dots, and then rest", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/grants`);
  await expect.poll(() => moving(page)).toBe(3);
  await page.clock.runFor(300);
  const early = await seen(page);
  await page.clock.runFor(1_500);
  const there = await seen(page);
  early.forEach((e, i) => expect(e).not.toBe(there[i]));
  expect(await moving(page)).toBe(0);
  // at rest nothing is drawn: the same dots a while later
  await page.clock.runFor(5_000);
  expect(await seen(page)).toEqual(there);
});

test("one page's prints become the next one's", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/grants`);
  await page.clock.runFor(2_000);
  await page.locator('.tabs a[href="/passkeys"], .rail .to[href="/passkeys"]').filter({ visible: true }).click();
  await expect(title(page)).toHaveText("Passkeys");
  expect(await moving(page)).toBe(1);
  await page.clock.runFor(380);
  const between = await seen(page);
  await page.clock.runFor(900);
  const there = await seen(page);
  expect(between).not.toEqual(there);
  expect(await moving(page)).toBe(0);
});

test("the telephone rings when something needs you, and is quiet again", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/`);
  await expect.poll(() => moving(page)).toBeGreaterThan(0);
  await page.clock.runFor(1_500);
  const rings = await seen(page);
  await page.clock.runFor(2_500);
  const there = await seen(page);
  expect(rings[0]).not.toBe(there[0]);
  expect(rings[1]).toBe(there[1]);
  await page.clock.runFor(2_000);
  expect(await seen(page)).toEqual(there);
});

test("a yes pulls each colour down, one print after the other; a no takes the colour off", async ({ page, context }) => {
  await story(page, context);
  board.approval(s, "b");
  await page.goto(`${s.origin}/approve/a`);
  await page.clock.runFor(2_000);
  const planned = await seen(page);
  board.approval(s, "a", { answer: { answer: "approved", answered: board.NOW }, job: {} });
  await page.clock.runFor(8_000);
  await expect(title(page)).toHaveText("Done");
  await page.clock.runFor(150);
  const first = await seen(page);
  expect(first[0]).not.toBe(planned[0]);
  await page.clock.runFor(2_000);
  expect(await prints(page)).toEqual(["tunnel a", "sign e", "bell c"]);
  await page.goto(`${s.origin}/approve/b`);
  await page.clock.runFor(2_000);
  const before = await covered(page);
  board.approval(s, "b", { answer: { answer: "denied", answered: board.NOW } });
  await page.clock.runFor(8_000);
  await expect(title(page)).toHaveText("Nothing changed");
  await page.clock.runFor(2_000);
  expect(before).toBeGreaterThan(0.9);
  expect(await covered(page)).toBeLessThan(0.5);
});

test("a grant ended leaves the row, and the others make room", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/grants`);
  await page.clock.runFor(2_000);
  await page.locator("[data-k=g-runner] form button").click();
  await expect(page.locator("#main .row[data-k=g-runner]:not(.going)")).toHaveCount(0);
  await page.clock.runFor(300);
  // still there, its dots going
  expect(await prints(page)).toHaveLength(3);
  await page.clock.runFor(1_500);
  expect(await prints(page)).toEqual(["pencil d", "loupe c"]);
  const widths = await page.evaluate(() => [...document.querySelectorAll("#main>.series>canvas")].map((c) => Math.round(c.getBoundingClientRect().width)));
  expect(Math.abs(widths[0] - widths[1])).toBeLessThanOrEqual(1);
});

test("a print that is touched changes its inks, and means nothing", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/grants`);
  await page.clock.runFor(2_000);
  const before = await seen(page);
  await page.locator("#main>.series>canvas").first().click();
  await page.clock.runFor(1_000);
  expect(await prints(page)).toEqual(["pencil g", "match g", "loupe c"]);
  expect((await seen(page))[0]).not.toBe(before[0]);
  await expect(page).toHaveURL(`${s.origin}/grants`);
});

test("with Reduce Motion every print is simply there", async ({ page, context }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await story(page, context);
  await page.goto(`${s.origin}/`);
  await expect.poll(async () => (await covered(page)) > 0.5).toBe(true);
  const there = await seen(page);
  expect(await moving(page)).toBe(0);
  await page.clock.runFor(4_000);
  expect(await seen(page)).toEqual(there);
});

test("with Reduce Motion the key on the sheet keeps its inks while the device looks", async ({ page, context }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await story(page, context);
  await page.route("**/api/webauthn?*", () => {});
  await page.goto(`${s.origin}/`);
  await page.click('a[href^="/approve/"]');
  await page.click(".answers button[value=approve]");
  const key = page.locator(".sheet canvas");
  const inks: (string | null)[] = [];
  for (let beat = 0; beat < 5; beat++) {
    inks.push(await key.getAttribute("data-v"));
    await page.clock.runFor(500);
  }
  expect(new Set(inks)).toEqual(new Set(["a"]));
});

test("the dark scheme prints on dark paper", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/grants`);
  await page.clock.runFor(2_000);
  const day = await seen(page);
  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(async () => (await seen(page))[0] !== day[0]).toBe(true);
});

test("a frame of ten prints takes a fraction of a screen's", async ({ page, context }) => {
  await story(page, context);
  await page.goto(`${s.origin}/activity`);
  await page.clock.runFor(2_000);
  // the time the page's own script takes for one frame while all ten develop
  const took = await page.evaluate(async () => {
    const P = (window as unknown as { moiPrints: { large(): HTMLCanvasElement[]; develop(c: HTMLCanvasElement): void } }).moiPrints;
    const real = window.requestAnimationFrame, frames: FrameRequestCallback[] = [];
    window.requestAnimationFrame = (f) => frames.push(f);
    const all = P.large();
    all.forEach((c) => P.develop(c));
    const times: number[] = [];
    for (let i = 0; i < 20 && frames.length; i++) {
      const f = frames.shift()!, from = Date.now();
      f(performance.now() + i * 40);
      times.push(Date.now() - from);
    }
    window.requestAnimationFrame = real;
    return { prints: all.length, frames: times.length, median: times.sort((a, b) => a - b)[Math.floor(times.length / 2)] };
  });
  expect(took.prints).toBe(10);
  expect(took.frames).toBeGreaterThan(5);
  expect(took.median).toBeLessThan(16);
});
