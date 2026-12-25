// The board's look, held: colours, type, spacing, motion, Reduce Motion, sizes and speed, and what a
// person with a screen reader or large text meets. ARCHITECTURE.md § The connector (The look).
import { expect, test, type Page } from "@playwright/test";
import { Server, signedIn, waiting } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

const vars = (page: Page, names: string[]) =>
  page.evaluate((n) => n.map((v) => getComputedStyle(document.documentElement).getPropertyValue(v).trim().toUpperCase()), names);

test("the inks are the board's, by day and at night", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  const names = ["--paper", "--ink", "--ink2", "--soft", "--pink", "--stamp", "--line"];
  expect(await vars(page, names)).toEqual(["#F5F0E6", "#2B3A8F", "#56608F", "#8FA0EA", "#FF7EB6", "#E85A9A", "#2B3A8F"]);
  await page.emulateMedia({ colorScheme: "dark" });
  expect(await vars(page, names)).toEqual(["#17181F", "#E6E3F4", "#A8A6C2", "#7E8FE0", "#FF8CC0", "#FF8CC0", "#9DB0FF"]);
  // pink is never the colour of body words
  const pinkWords = await page.evaluate(() => [...document.querySelectorAll("main p, main b, main span:not(.chip):not(.stamp):not(.exit)")].filter((e) => getComputedStyle(e).color === "rgb(255, 140, 192)").length);
  expect(pinkWords).toBe(0);
});

test("the type is the board's", async ({ page, context }, info) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.waitForTimeout(1300);
  const t = await page.evaluate(() => {
    const st = (q: string) => getComputedStyle(document.querySelector(q)!);
    return { h1: st("main h1").fontSize, h1family: st("main h1").fontFamily, ink: st("main h1").textShadow, h3: st("main h3").fontSize, body: st("body").fontSize, q: st("main .q").fontSize, mono: st("main .mono").fontSize, family: st("body").fontFamily };
  });
  expect(t.h1).toBe(info.project.name === "phone" ? "30px" : "38px");
  expect(t.h1family).toMatch(/^ui-serif, "New York", Georgia/);
  expect(t.ink).toBe("rgba(255, 126, 182, 0.6) 2px 1.5px 0px");
  expect([t.h3, t.body, t.q, t.mono]).toEqual(["17px", "15px", "13.5px", "12px"]);
  expect(t.family).toMatch(/^-apple-system/);
});

test("every list of blocks is spaced the same: 16 px under what heads it", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  await waiting(app, "ssh down");
  await app.call("moi_read", { command: "status" });
  for (const path of ["/", "/grants", "/activity", "/passkeys"]) {
    await page.goto(`${s.origin}${path}`);
    await page.waitForTimeout(1300);
    const gaps = await page.evaluate(() =>
      [...document.querySelectorAll("main .head")].filter((h) => h.nextElementSibling && getComputedStyle(h.nextElementSibling).display !== "none").map((h) => Math.round(h.nextElementSibling!.getBoundingClientRect().top - h.getBoundingClientRect().bottom)),
    );
    for (const g of gaps) expect(g, path).toBe(16);
    const between = await page.evaluate(() => [...document.querySelectorAll("main .blocks")].map((b) => getComputedStyle(b).rowGap));
    for (const g of between) expect(g, path).toBe("12px");
  }
});

test("a page's script and styles stay under 60 KB, and it paints within a second on LTE", async ({ page, context }) => {
  await signedIn(page, context, s);
  const sizes = await Promise.all(["/assets/moi.css", "/assets/moi.js"].map(async (p) => (await (await fetch(s.origin + p)).arrayBuffer()).byteLength));
  expect(sizes[0] + sizes[1]).toBeLessThan(60 * 1024);
  const cdp = await context.newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: 70, downloadThroughput: (12 * 1024 * 1024) / 8, uploadThroughput: (3 * 1024 * 1024) / 8 });
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  await page.goto(`${s.origin}/grants`);
  await page.waitForFunction(() => performance.getEntriesByName("first-contentful-paint").length > 0);
  const fcp = await page.evaluate(() => performance.getEntriesByName("first-contentful-paint")[0].startTime);
  expect(fcp).toBeLessThan(1000);
});

test("only transform, opacity and the inks move", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  const moved = await page.evaluate(() => {
    const props = new Set<string>();
    for (const sheet of document.styleSheets)
      for (const rule of sheet.cssRules)
        if (rule instanceof CSSKeyframesRule)
          for (const frame of rule.cssRules) for (const p of (frame as CSSKeyframeRule).style) props.add(p);
    return [...props];
  });
  const allowed = ["transform", "opacity", "text-shadow", "background-position-x", "background-position-y", "box-shadow", "clip-path", "mask-position", "-webkit-mask-position", "-webkit-mask-position-x", "-webkit-mask-position-y", "mask-position-x", "mask-position-y"];
  expect(moved.filter((p) => !allowed.includes(p))).toEqual([]);
});

test("every motion is the board's: waiting, arriving, the stamp, the sheet, the press", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  for (const c of ["status", "log", "diff"]) await app.call("moi_read", { command: c });
  await page.goto(`${s.origin}/`);
  const rows = await page.evaluate(() => [...document.querySelectorAll(".arrive .card > .row")].map((r) => r.getAnimations().map((x) => x.effect?.getTiming().delay)[0]));
  expect(rows.slice(0, 3)).toEqual([250, 360, 470]);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  const a = await page.evaluate(() => {
    const anim = (q: string) => (document.querySelector(q)?.getAnimations() ?? []).map((x) => ({ name: (x as CSSAnimation).animationName, d: x.effect?.getTiming().duration, delay: x.effect?.getTiming().delay, easing: getComputedStyle(document.querySelector(q)!).animationTimingFunction }));
    const btn = getComputedStyle(document.querySelector(".btn")!);
    const sheet = getComputedStyle(document.querySelector(".sheet")!);
    return { title: anim("main h1"), press: [btn.transitionProperty, btn.transitionDuration], sheet: [sheet.transitionDuration] };
  });
  expect(a.title[0]).toMatchObject({ name: "inkin", d: 900, easing: "cubic-bezier(0.2, 1, 0.3, 1)" });
  expect(a.press).toEqual(["transform", "0.15s"]);
  expect(a.sheet[0]).toBe("0.5s");
  // the stamp
  await page.click("button[value=approve]");
  await page.waitForSelector(".stamp");
  const stamp = await page.evaluate(() => document.querySelector(".stamp")!.getAnimations().map((x) => [(x as CSSAnimation).animationName, x.effect?.getTiming().duration, x.effect?.getTiming().delay]));
  expect(stamp).toEqual([["stamp", 450, 0], ["ring", 500, 420]]);
  // waiting dots drift 6 px every 1.2 s
  const drift = await page.evaluate(() => {
    const d = document.createElement("div");
    d.className = "ht";
    document.body.append(d);
    const x = d.getAnimations()[0];
    return [(x as CSSAnimation).animationName, x.effect?.getTiming().duration, x.effect?.getTiming().iterations, x.effect?.getTiming().easing];
  });
  expect(drift).toEqual(["drift", 1200, Infinity, "linear"]);
});

test("with Reduce Motion nothing slides and the dots stand still", async ({ page, context }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  const still = await page.evaluate(() => {
    const row = document.querySelector(".arrive .card > .row")!.getAnimations()[0];
    const d = document.createElement("div");
    d.className = "ht";
    document.body.append(d);
    return { row: [(row as CSSAnimation).animationName, row.effect?.getTiming().duration], dots: d.getAnimations().length };
  });
  expect(still.row).toEqual(["fade", 150]);
  expect(still.dots).toBe(0);
});

test("a screen reader finds its way, and large text fits", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  for (const path of ["/", `/approve/${id}`, "/grants", "/activity", "/passkeys"]) {
    await page.goto(`${s.origin}${path}`);
    const faults = await page.evaluate(() => {
      const out: string[] = [];
      if (document.documentElement.lang !== "en") out.push("no lang");
      if (document.querySelectorAll("main").length !== 1) out.push("not one main");
      for (const b of document.querySelectorAll("button, a")) {
        const name = (b.getAttribute("aria-label") ?? b.textContent ?? "").trim();
        if (!name && getComputedStyle(b).display !== "none") out.push(`no name: ${b.outerHTML.slice(0, 80)}`);
      }
      for (const i of document.querySelectorAll("input:not([type=hidden]), textarea")) {
        const labelled = i.closest("label") || i.getAttribute("aria-label") || (i.id && document.querySelector(`label[for="${i.id}"]`));
        if (!labelled) out.push(`no label: ${i.outerHTML.slice(0, 80)}`);
      }
      return out;
    });
    expect(faults, path).toEqual([]);
    // 150 % text, as the browser zooms: a narrower page, nothing wider than the screen
    const size = page.viewportSize()!;
    await page.setViewportSize({ width: Math.round(size.width / 1.5), height: Math.round(size.height / 1.5) });
    await page.waitForTimeout(100);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    await page.setViewportSize(size);
    expect(wide, path).toBeLessThanOrEqual(1);
  }
});

test("the quiet ink can be read on the paper", async ({ page, context }) => {
  await signedIn(page, context, s);
  await page.goto(`${s.origin}/`);
  const ratio = (a: string, b: string) => {
    const lum = (hex: string) => {
      const [r, g, bl] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
    };
    const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m);
    return (x + 0.05) / (y + 0.05);
  };
  expect(ratio("#56608F", "#F5F0E6")).toBeGreaterThan(4.5);
  expect(ratio("#A8A6C2", "#17181F")).toBeGreaterThan(4.5);
  expect(ratio("#2B3A8F", "#F5F0E6")).toBeGreaterThan(7);
});
