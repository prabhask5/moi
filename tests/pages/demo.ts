// The demo, opened in a browser: how the tests play a scene of it. ARCHITECTURE.md § The app (The demo).
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { BrowserContext, Page } from "@playwright/test";
import type { Server } from "./helpers";

/** A state or a movement of the app, by its name (scenes.js). */
export type Scene = { id: string; name: string; at: string };
const SCENES = readFileSync(join(__dirname, "scenes.js"), "utf8");
const modules = "document.querySelector('script[type=module]').src.replace(/app\\.js$/, '')";
/** Runs `then` in the page, with the scenes and the demo's own modules. */
const inside = <T>(page: Page, then: string): Promise<T> =>
  page.evaluate(`Promise.all(["world.js", "moves.js", "demo.js"].map((f) => import(${modules} + f))).then(async ([world, moves, demo]) => {
    const { scenes, hands } = (${SCENES.slice(SCENES.indexOf("(({")).trim()})(world, moves);
    ${then}
  })`);

/** Open it, without the television that opens it: here that would lay a page over the one that is played. */
export async function open(_: BrowserContext, page: Page, s: Server, at = "/server") {
  await page.addInitScript(() => sessionStorage.setItem("moi/demo:open", "1"));
  await page.goto(`${s.origin}/demo${at}`);
  await page.locator("html.ready").waitFor({ state: "attached" });
}
/** Every scene. */
export const scenes = (page: Page): Promise<Scene[]> => inside(page, "return scenes.map(({ id, name, at }) => ({ id, name, at }));");
/** Play one from its beginning. */
export const play = (page: Page, id: string) =>
  inside<void>(page, `const scene = scenes.find((x) => x.id === ${JSON.stringify(id)}), plays = async () => {
      const h = hands(await demo.stands(scene));
      if (scene.opens) return h.film();
      if (scene.lock) h.lock(scene.lock === true ? 0 : scene.lock);
      return scene.play?.(h);
    };
    void plays();`);
/** What goes wrong on a page from now on. */
export function troubles(page: Page): string[] {
  const all: string[] = [];
  page.on("pageerror", (e) => all.push(`${e.name}: ${e.message} ${e.stack}`.slice(0, 400)));
  page.on("console", (m) => {
    if (m.type() === "error") all.push(m.text().slice(0, 300));
  });
  return all;
}
