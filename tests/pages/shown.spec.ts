// The journeys of the demo show all that moi can show: they are played, on a phone's and a computer's size, and
// the browser says which pieces of the app's code ran. What makes a page, a message or a movement and never ran
// is in no journey, and has to be in unshown.ts, with the reason. ARCHITECTURE.md § The app (The demo).
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Browser, expect, test } from "@playwright/test";
import { open, troubles } from "./demo";
import { Server } from "./helpers";
import { UNSHOWN } from "./unshown";

/** What makes something that can be seen. */
const FILES = ["pages", "settings", "asking", "gate", "passcode", "messages", "moves", "patch", "graph", "stamp", "opening", "way", "parts", "words", "app", "terminal"];
const SIZES = {
  phone: { viewport: { width: 402, height: 874 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true },
  computer: { viewport: { width: 1280, height: 832 } },
};
/** Whether a piece of code has words somebody reads, or makes something move: the rest is not to be seen. */
const MOVES = readFileSync(join(__dirname, "../../src/web/moves.js"), "utf8").matchAll(/^export const (\w+) = \((?:cv|el|r)\b/gm);
const moves = new RegExp(`\\b(${[...MOVES].map((m) => m[1]).filter((n) => !["near", "stop", "isMoving", "put"].includes(n)).join("|")})\\(`);
const shows = (piece: string) => {
  const said = [...piece.matchAll(/"((?:[^"\\]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g)].map((m) => (m[1] ?? m[2]).replace(/\$\{[^}]*\}/g, " ").replace(/<[^>]*>/g, " "));
  return moves.test(piece) || said.some((t) => /^\s*\p{Lu}\p{Ll}{2,}/u.test(t) || /\p{L}{2,} \p{L}{2,}/u.test(t));
};
type Seen = { took: Record<string, Record<string, number[]>>; ran: Map<string, { text: string; on: Uint8Array }>; moves: Set<string>; missed: string[]; wrong: string[] };

async function plays(browser: Browser, s: Server, size: keyof typeof SIZES, seen: Seen) {
  const context = await browser.newContext(SIZES[size]), page = await context.newPage();
  const wrong = troubles(page);
  await page.addInitScript(() => {
    const names = ((window as unknown as { moved: Set<string> }).moved = new Set<string>());
    // no frame is drawn while a journey is hurried through, so nothing says that it starts: what there is, is asked
    const all = Document.prototype.getAnimations;
    Document.prototype.getAnimations = function () {
      const is = all.call(this);
      for (const a of is) if (a instanceof CSSAnimation) names.add(a.animationName);
      return is;
    };
  });
  await page.coverage.startJSCoverage({ resetOnNavigation: false });
  await open(context, page, s, "/");
  const { missed, took } = await page.evaluate(async () => {
    const at = document.querySelector<HTMLScriptElement>("script[type=module]")!.src.replace(/app\.js$/, "");
    const [{ through, told }, { JOURNEYS }] = await Promise.all([import(at + "player.js"), import(at + "journeys.js")]);
    for (let i = 0; i < JOURNEYS.length; i++) await through(i);
    return { missed: told.missed, took: told.took };
  });
  seen.took[size] = took;
  seen.missed.push(...missed.map((m: string) => `${size}: ${m}`));
  seen.wrong.push(...wrong.map((w) => `${size}: ${w}`));
  for (const n of await page.evaluate(() => [...(window as unknown as { moved: Set<string> }).moved])) seen.moves.add(n);
  for (const file of await page.coverage.stopJSCoverage()) {
    const name = file.url.split("/").pop()!.replace(/\.js$/, "");
    if (!FILES.includes(name) || !file.source) continue;
    const on = new Uint8Array(file.source.length);
    // each range says of its own piece whether it ran, the inner ones after the outer
    for (const f of file.functions) for (const r of f.ranges) on.fill(r.count > 0 ? 1 : 0, r.startOffset, r.endOffset);
    const had = seen.ran.get(name);
    if (had) had.on.forEach((v, i) => v && (on[i] = 1));
    seen.ran.set(name, { text: file.source, on });
  }
  await context.close();
}

test("the journeys show everything that moi can show", async ({ browser }) => {
  test.skip(test.info().project.name !== "phone", "both sizes are played in one go");
  test.setTimeout(900_000);
  const s = await Server.start("demo = true\n"), seen: Seen = { took: {}, ran: new Map(), moves: new Set(), missed: [], wrong: [] };
  try {
    for (const size of ["phone", "computer"] as const) await plays(browser, s, size, seen);
  } finally {
    s.stop();
  }
  expect(seen.missed).toEqual([]);
  // (one journey shows a page that breaks: that one says why in the console)
  expect(seen.wrong.filter((w) => !w.includes("dayWords"))).toEqual([]);
  // the line of the bar is cut as long as each moment takes
  const kept = join(__dirname, "../../src/web/lengths.js"), text = readFileSync(kept, "utf8");
  const round = (o: object) => JSON.parse(JSON.stringify(o, (_, v) => (typeof v === "number" ? Math.round(v / 100) * 100 : v ?? 0)));
  if (process.env.MOI_UPDATE_GOLDEN) writeFileSync(kept, `${text.slice(0, text.indexOf("export"))}export const LENGTHS = ${JSON.stringify(round(seen.took), null, 1).replace(/\n\s+(?=[\d\]])/g, " ")};\n`);
  else {
    const said = JSON.parse(text.slice(text.indexOf("{", text.indexOf("export")), text.lastIndexOf(";"))) as Seen["took"];
    const far = Object.entries(round(seen.took) as Seen["took"]).flatMap(([size, all]) => Object.entries(all).filter(([name, l]) => l.some((ms, i) => Math.abs(ms - (said[size]?.[name]?.[i] ?? 0)) > 400 + ms * 0.15)).map(([name]) => `${size}: ${name}`));
    expect(far, "MOI_UPDATE_GOLDEN=1 writes src/web/lengths.js again").toEqual([]);
  }
  const never: string[] = [], used = new Set<string>();
  for (const name of FILES) {
    const file = seen.ran.get(name);
    expect(file, `${name}.js was used`).toBeTruthy();
    const { text, on } = file!;
    for (let i = 0; i < text.length; i++) {
      if (on[i]) continue;
      let to = i;
      while (to < text.length && !on[to]) to++;
      const piece = text.slice(i, to).replace(/\s+/g, " ").trim(), why = UNSHOWN.find(([f, code]) => f === name && piece.includes(code));
      if (why) used.add(why.join());
      else if (shows(piece)) never.push(`${name}.js:${text.slice(0, i).split("\n").length}: ${piece.slice(0, 200)}`);
      i = to;
    }
  }
  expect(never).toEqual([]);
  // nothing stands in the list that a journey shows by now
  expect(UNSHOWN.filter((u) => !used.has(u.join())).map((u) => u.slice(0, 2).join(": "))).toEqual([]);
  const style = readFileSync(join(__dirname, "../../src/web/style.css"), "utf8");
  const names = [...style.matchAll(/@keyframes ([\w-]+)/g)].map((m) => m[1]);
  expect(names.filter((n) => !seen.moves.has(n))).toEqual([]);
  // of two with the same name the later one counts in the whole page, and the other is never seen
  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([]);
});
