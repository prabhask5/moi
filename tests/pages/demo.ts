// The demo, opened in a browser: how the tests play a scene of it. ARCHITECTURE.md § The app (The demo).
import type { BrowserContext, Page } from "@playwright/test";
import type { Server } from "./helpers";

export type Scene = { id: string; name: string; at: string };

/** Turn the demo on for this browser and open it. */
export async function open(context: BrowserContext, page: Page, s: Server, at = "/server") {
  await context.addCookies([{ name: "moi-demo", value: "on", url: s.origin }]);
  await page.goto(`${s.origin}/demo${at}`);
  await page.locator("#demo").waitFor();
  await page.locator("html.ready").waitFor({ state: "attached" });
}
const modules = "document.querySelector('script[type=module]').src.replace(/app\\.js$/, '')";
/** Every scene, in the order of the bar. */
export const scenes = (page: Page): Promise<Scene[]> => page.evaluate(`import(${modules} + "scenes.js").then((m) => m.SCENES.map(({ id, name, at }) => ({ id, name, at })))`);
/** Play one from its beginning. */
export const play = (page: Page, id: string) => page.evaluate(`import(${modules} + "demo.js").then((m) => void m.play(${JSON.stringify(id)}))`);
/** What goes wrong on a page from now on. */
export function troubles(page: Page): string[] {
  const all: string[] = [];
  page.on("pageerror", (e) => all.push(`${e.name}: ${e.message} ${e.stack}`.slice(0, 400)));
  page.on("console", (m) => {
    if (m.type() === "error") all.push(m.text().slice(0, 300));
  });
  return all;
}
