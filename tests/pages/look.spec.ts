// The board's look, held: colours, type, spacing, motion, Reduce Motion, sizes and speed, and what a
// person with a screen reader or large text meets. ARCHITECTURE.md § The connector (The look).
import { expect, test, type Page } from "@playwright/test";
import * as board from "./board";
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
  expect(await vars(page, names)).toEqual(["#17181F", "#E6E3F4", "#A8A6C2", "#7E8FE8", "#FF8CC0", "#FF8CC0", "#9DB0FF"]);
  // pink is never the colour of body words
  const pinkWords = await page.evaluate(() => [...document.querySelectorAll("main p, main b, main span:not(.chip):not(.stamp):not(.exit)")].filter((e) => getComputedStyle(e).color === "rgb(255, 140, 192)" && !e.closest(".chip")).length);
  expect(pinkWords).toBe(0);
});

test("the type is the board's", async ({ page, context }, info) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  await page.goto(`${s.origin}/approve/${id}`);
  await page.waitForTimeout(1300);
  const t = await page.evaluate(() => {
    const st = (q: string) => getComputedStyle(document.querySelector(q)!);
    return { h1: st("main h1").fontSize, h1family: st("main h1").fontFamily, ink: st("main h1").textShadow, h2: st("main h2").fontSize, body: st("body").fontSize, q: st("main .q").fontSize, mono: st("main .mono").fontSize, family: st("body").fontFamily };
  });
  expect(t.h1).toBe(info.project.name === "phone" ? "30px" : "40px");
  expect(t.h1family).toMatch(/^ui-serif, "New York", Georgia/);
  expect(t.ink).toBe("rgba(255, 126, 182, 0.6) 2px 1.5px 0px");
  expect([t.h2, t.body, t.q, t.mono]).toEqual(["21px", "15px", "13.5px", "12px"]);
  expect(t.family).toMatch(/^-apple-system/);
});

test("every list of blocks is spaced the same: 16 px under what heads it, 12 px between", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.calls(s);
  board.windows(s);
  board.approval(s, "a");
  board.approval(s, "b", { answer: { answer: "approved", answered: board.NOW }, job: {} });
  board.approval(s, "c", { answer: { answer: "expired" } });
  for (const path of ["/", "/grants", "/activity", "/passkeys", "/approve/a", "/approve/b", "/approve/c", "/grants/claude/writes"]) {
    await page.goto(`${s.origin}${path}`);
    await page.waitForTimeout(1300);
    const lists = await page.evaluate(() =>
      [...document.querySelectorAll("main .blocks")].filter((b) => b.getClientRects().length).map((b) => {
        const over = b.previousElementSibling ?? b.parentElement!.previousElementSibling!, top = b.getBoundingClientRect().top;
        const inside = [...b.children].map((c) => c.getBoundingClientRect());
        return { under: Math.round(top - over.getBoundingClientRect().bottom), between: inside.slice(1).map((r, i) => Math.round(r.top - inside[i].bottom)) };
      }),
    );
    expect(lists.length, path).toBeGreaterThan(0);
    for (const l of lists) {
      expect(l.under, path).toBe(16);
      for (const g of l.between) expect(g, path).toBe(12);
    }
  }
});

test("a page's script and styles stay under 60 KB, and it paints within a second on LTE", async ({ page, context }) => {
  await signedIn(page, context, s);
  const size = async (p: string) => (await (await fetch(s.origin + p)).arrayBuffer()).byteLength;
  expect((await size("/assets/moi.css")) + (await size("/assets/moi.js")) + (await size("/assets/prints.js"))).toBeLessThan(60 * 1024);
  expect(await size("/assets/prints.bin")).toBeLessThan(40 * 1024);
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
  const allowed = ["transform", "opacity", "text-shadow", "clip-path", "stroke-dashoffset"];
  expect(moved.filter((p) => !allowed.includes(p))).toEqual([]);
});

test("every motion is the board's: rows, titles, the stamp, the line of time, the press", async ({ page, context }) => {
  await signedIn(page, context, s);
  board.grants(s);
  board.calls(s);
  board.approval(s, "a");
  board.approval(s, "b", { answer: { answer: "approved", answered: board.NOW }, job: {} });
  // the first motion of an element: its name, how long, after how long, its curve
  const motion = (q: string) => page.evaluate((q) => [...document.querySelectorAll(q)].map((e) => { const a = e.getAnimations()[0] as CSSAnimation, t = a?.effect?.getTiming(); return a ? [a.animationName, t!.duration, Math.round(t!.delay!), getComputedStyle(e).animationTimingFunction] : null; }), q);
  await page.goto(`${s.origin}/activity`);
  const rows = await motion("main .blocks > *");
  expect(rows.slice(0, 3)).toEqual([160, 250, 340].map((d) => ["rowin", 550, d, "cubic-bezier(0.2, 1.2, 0.3, 1)"]));
  expect((await motion("main h1"))[0]).toEqual(["inkin", 900, 80, "cubic-bezier(0.2, 1, 0.3, 1)"]);
  await page.goto(`${s.origin}/approve/a`);
  expect((await motion(".drain .lit")).find(Boolean)).toEqual(["lit", 1800, 0, "ease-in-out"]);
  expect(await page.evaluate(() => { const b = getComputedStyle(document.querySelector(".btn")!); return [b.transitionProperty, b.transitionDuration]; })).toEqual(["scale", "0.15s"]);
  await page.goto(`${s.origin}/approve/b`);
  expect((await motion(".stamp"))[0]).toEqual(["stamp", 450, 450, "cubic-bezier(0.5, 0, 0.6, 1.4)"]);
});

test("with Reduce Motion nothing moves", async ({ page, context }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await signedIn(page, context, s);
  board.grants(s);
  board.approval(s, "a");
  for (const path of ["/", "/approve/a", "/grants"]) {
    await page.goto(`${s.origin}${path}`);
    expect(await page.evaluate(() => document.getAnimations().map((a) => (a as CSSAnimation).animationName)), path).toEqual([]);
  }
});

test("a screen reader finds its way, and large text fits", async ({ page, context }) => {
  const app = await signedIn(page, context, s);
  const id = await waiting(app, "ssh down");
  for (const path of ["/", `/approve/${id}`, "/grants", "/activity", "/passkeys", "/signin", "/setup/none"]) {
    await page.goto(`${s.origin}${path}`);
    const faults = await page.evaluate(() => {
      const out: string[] = [];
      if (document.documentElement.lang !== "en") out.push("no lang");
      if (document.querySelectorAll("main").length !== 1) out.push("not one main");
      if (document.querySelectorAll("main h1").length !== 1) out.push("not one title");
      for (const c of document.querySelectorAll("canvas")) if (!c.closest("[aria-hidden=true]")) out.push(`a print that is read out: ${c.outerHTML}`);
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
