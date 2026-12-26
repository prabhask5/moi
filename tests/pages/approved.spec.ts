// The app against the design that was approved: approved/app.html is that design as it was built to be
// looked at, with the demo's names in it. Both run on one clock that the test turns, so a page, or the
// middle of a movement, is compared pixel by pixel at the same millisecond. ARCHITECTURE.md § Testing.
import { type Browser, expect, type Page, test } from "@playwright/test";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { PNG } from "pngjs";
import { clock, goOn } from "./clock";
import { play } from "./demo";
import { Server } from "./helpers";

const DESIGN = pathToFileURL(join(__dirname, "approved/app.html")).href;
let s: Server;
test.beforeAll(async () => {
  s = await Server.start("demo = true\n");
});
test.afterAll(() => s.stop());

/** A tap in the design and the same one in the app, `at` a moment. */
type Tap = [at: number, design: string, app: string];
/** The scene, the design's page, when to look, how much may differ (%), taps, what the design is told first. */
type Look = { scene: string; page: string; at: number[]; most?: number; taps?: Tap[]; before?: string };
const PHONE: Look[] = [
  { scene: "opens", page: "open", at: [120, 240, 350, 600, 900, 1200, 1700, 1900, 2300, 3500], most: 0.5 },
  { scene: "home", page: "home", at: [60, 200, 400, 700, 3000] },
  { scene: "home", page: "home", at: [2700, 3100], taps: [[2000, '.nold [data-do="oldkeep"]', '[data-do="answer:no"]']] },
  { scene: "home", page: "home", at: [2200, 2600, 3400], taps: [[2000, '[data-do="ctx"]', '[data-do="link"]']] },
  { scene: "home-phone", page: "noring", at: [2500] },
  { scene: "stopped", page: "daemon", at: [2500] },
  { scene: "apps", page: "apps", at: [300, 3000] },
  { scene: "apps", page: "apps", at: [2100, 2250, 2500, 3500], taps: [[2000, '[data-go="app:Photos"]', '[data-go="/apps/photos"]']] },
  { scene: "apps", page: "apps", at: [2120, 2300, 2900], taps: [[2000, '[data-app="Media"] [data-do="mute"]', '[data-do="mute"][data-on="media"]']] },
  { scene: "apps", page: "apps", at: [3400, 3700, 4400, 5000, 6500], most: 1.6, taps: [[2000, '[data-app="Media"] [data-do="restart"]', '[data-do="restart"][data-on="media"]'], [3000, '[data-do^="restart2"]', '[data-do="restart!"]']] },
  { scene: "app-page", page: "app:Photos", at: [3000] },
  { scene: "app-down", page: "app:Media", at: [3000] },
  { scene: "ask-moved", page: "changed", at: [2500] },
  { scene: "ask-late", page: "expired", at: [400, 2500] },
  { scene: "ask-denied", page: "denied", at: [300, 800, 1200, 1600, 3000] },
  { scene: "ask", page: "approve", at: [2600, 3300, 4000, 4700, 5600, 6400, 7200, 8000, 9000, 10500], taps: [[2000, '[data-go="face"]', '[data-do="approve"]']] },
  { scene: "mcp", page: "mcp", at: [3000], most: 2 },
  { scene: "mcp", page: "mcp", at: [2200, 3000], most: 2, taps: [[2000, '.gr:nth-child(2) [data-do="endg"]', '[data-do="end:grant"][data-on="checks"]']] },
  { scene: "writes", page: "writes", at: [3000] },
  { scene: "server", page: "srv", at: [400, 3000], most: 1.2 },
  { scene: "server", page: "srv", at: [2150, 2400, 3400], taps: [[2000, '[data-go="backups"]', '[data-go="/server/backups"]']] },
  { scene: "metrics", page: "metrics", at: [600, 3000] },
  { scene: "metrics", page: "metrics", at: [3300, 3500, 4200], most: 1.6, taps: [[3000, ".sg button:nth-child(3)", ".choice button:nth-child(3)"]] },
  { scene: "backups", page: "backups", at: [3000] },
  { scene: "backups", page: "backups", at: [4000, 9000], most: 1.6, taps: [[2000, '[data-do="bak"]', '[data-do="backup"]']] },
  { scene: "backups-bad", page: "bakfail", at: [2500], most: 1 },
  { scene: "adguard", page: "adguard", at: [3000] },
  { scene: "adguard-wrong", page: "notset", at: [2500] },
  { scene: "secrets", page: "secrets", at: [3000] },
  { scene: "logs", page: "logs", at: [3000] },
  { scene: "logs", page: "logs", at: [2600, 3400, 4700, 5600], taps: [[2000, '[data-do^="undo"]', '[data-do="undo"]']] },
  { scene: "devbox", page: "devbox", at: [3000] },
  { scene: "devbox", page: "devbox", at: [5500], taps: [[2000, '[data-do="wake"]', '[data-do="wake"]']] },
  { scene: "settings", page: "settings", at: [3000] },
  { scene: "set-1", page: "set1", at: [500, 2500] },
  { scene: "set-2", page: "set2", at: [2500] },
  { scene: "set-3", page: "set3", at: [2500] },
  { scene: "signin", page: "signin", at: [2500] },
];
const COMPUTER: [scene: string, page: string, most?: number][] = [["apps", "apps", 1.6], ["server-bad", "srv", 2], ["metrics", "metrics", 1.8], ["ask", "approve", 1.6], ["term", "term"], ["add", "add", 1.8]];

const alone = "#demo,.finger-tip{display:none!important}body{padding-top:0!important}";
const only = (page: Page, rules: string) =>
  page.evaluate((css) => {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  }, rules);

/** The two pages, on a clock each that stands still. */
async function both(browser: Browser, wide: boolean, dark: boolean) {
  const userAgent = wide ? "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.0 Safari/605.1.15" : "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1";
  const make = async (size: { width: number; height: number }) => {
    const context = await browser.newContext({ viewport: size, deviceScaleFactor: wide ? 1 : 2, userAgent, colorScheme: dark ? "dark" : "light", serviceWorkers: "block", isMobile: false });
    const page = await context.newPage();
    await page.addInitScript(clock);
    return { context, page };
  };
  const a = await make(wide ? { width: 1280, height: 800 } : { width: 860, height: 930 }), b = await make(wide ? { width: 1280, height: 800 } : { width: 390, height: 844 });
  await a.page.goto(DESIGN);
  await b.context.addCookies([{ name: "moi-demo", value: "on", url: s.origin }]);
  await b.page.goto(`${s.origin}/demo/${wide ? "server" : ""}`);
  await b.page.locator("html.ready").waitFor({ state: "attached" });
  await a.page.waitForTimeout(500);
  await only(b.page, `${alone}${wide ? "" : ":root{--top:44px!important;--bottom:34px!important;--bar:94px!important}"}`);
  if (!wide) {
    await only(a.page, ".sb{display:none!important}#ph{border-radius:0!important}.wrap{display:block!important;padding:0!important;min-height:0!important}.case{border:0!important;padding:0!important;width:390px!important;height:844px!important;border-radius:0!important;box-shadow:none!important}#nav{margin-top:900px}");
    await Promise.all([goOn(a.page, 4000), goOn(b.page, 4000)]);
  }
  return { design: a.page, app: b.page, close: () => Promise.all([a.context.close(), b.context.close()]) };
}
/** How many of the pixels differ so that an eye sees it, in %. */
function differs(a: Buffer, b: Buffer): number {
  const x = PNG.sync.read(a), y = PNG.sync.read(b);
  expect([y.width, y.height]).toEqual([x.width, x.height]);
  let n = 0;
  for (let i = 0; i < x.data.length; i += 4) if (Math.max(Math.abs(x.data[i] - y.data[i]), Math.abs(x.data[i + 1] - y.data[i + 1]), Math.abs(x.data[i + 2] - y.data[i + 2])) > 40) n++;
  return (100 * n) / (x.data.length / 4);
}

test.describe("on a phone", () => {
  for (const [i, look] of PHONE.entries()) {
    test(`${look.scene}${look.taps ? `, ${look.taps.at(-1)![2]}` : ""} (${i})`, async ({ browser }, info) => {
      test.setTimeout(120_000);
      const { design, app, close } = await both(browser, false, false);
      await design.evaluate(([page, before]) => new Function("page", `Q={...W0S(),unlocked:1};${before};page==="open"?(document.querySelector("#ph").replaceChildren(),opens()):go(page)`)(page), [look.page, look.before ?? ""]);
      await play(app, look.scene);
      await app.waitForTimeout(120);
      let now = 0;
      for (const at of [...new Set([...look.at, ...(look.taps ?? []).map((t) => t[0])])].sort((x, y) => x - y)) {
        await Promise.all([goOn(design, at - now), goOn(app, at - now)]);
        now = at;
        for (const [when, a, b] of look.taps ?? []) {
          if (when !== at) continue;
          await design.evaluate((q) => document.querySelector("#ph .scr2:last-child")!.querySelector<HTMLElement>(q)!.click(), a);
          await app.evaluate((q) => [...document.querySelectorAll("#stage .view")].at(-1)!.querySelector<HTMLElement>(q)!.click(), b);
          await app.waitForTimeout(40);
        }
        if (!look.at.includes(at)) continue;
        const a = await design.locator("#ph").screenshot(), b = await app.screenshot(), off = differs(a, b);
        if (off > (look.most ?? 0.8)) {
          await info.attach(`${at} ms, approved`, { body: a, contentType: "image/png" });
          await info.attach(`${at} ms, built`, { body: b, contentType: "image/png" });
        }
        expect.soft(off, `${look.scene} at ${at} ms`).toBeLessThanOrEqual(look.most ?? 0.8);
      }
      await close();
    });
  }
});

test.describe("on a computer", () => {
  for (const dark of [false, true])
    for (const [scene, page, most = 0.8] of COMPUTER) {
      if (dark && scene === "add") continue;
      test(`${scene}${dark ? ", at night" : ""}`, async ({ browser }, info) => {
        test.setTimeout(90_000);
        const { design, app, close } = await both(browser, true, dark);
        await design.evaluate(([p, d]) => new Function("p", "d", 'turn++;Q={...W0S(),unlocked:1,gh:p==="srv"?1:0};document.body.innerHTML=D[p](d);document.body.style.background="none";rest(document);g9draw()')(p, d), [page, dark] as const);
        await goOn(app, 500);
        await play(app, scene);
        await app.waitForTimeout(150);
        await goOn(app, 3500);
        // the shell's own script is fetched when Terminal is opened
        if (scene === "term") {
          await app.locator(".xterm-rows").waitFor();
          await goOn(app, 2500);
        }
        const a = await design.screenshot(), b = await app.screenshot(), off = differs(a, b);
        await info.attach("approved", { body: a, contentType: "image/png" });
        await info.attach("built", { body: b, contentType: "image/png" });
        expect(off).toBeLessThanOrEqual(most);
        await close();
      });
    }
});
