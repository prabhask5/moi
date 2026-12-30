// The icon, as a browser gets it: on black where a device would fill it, alone in a tab.
// ARCHITECTURE.md § The app (The icon).
import { expect, type Page, test } from "@playwright/test";
import { Server } from "./helpers";

let s: Server;
test.beforeAll(async () => {
  s = await Server.start("demo = true\n");
});
test.afterAll(() => s.stop());

type Seen = { size: number[]; corners: number[][]; clear: number; box: number[] };
/** A picture's size, its corners, how many of its points are not solid, and where the mark is. */
const look = (page: Page, src: string) =>
  page.evaluate(async (at): Promise<Seen> => {
    const i = new Image();
    i.src = at;
    await i.decode();
    const [w, h] = [i.naturalWidth, i.naturalHeight], c = Object.assign(document.createElement("canvas"), { width: w, height: h }), x = c.getContext("2d")!;
    x.drawImage(i, 0, 0);
    const d = x.getImageData(0, 0, w, h).data, point = (a: number, b: number) => [...d.slice((b * w + a) * 4, (b * w + a) * 4 + 4)], box = [w, h, 0, 0];
    let clear = 0;
    for (let b = 0; b < h; b++)
      for (let a = 0; a < w; a++) {
        const [r, g, u, o] = point(a, b);
        if (o < 255) clear++;
        if (o > 8 && r + g + u > 24) [box[0], box[1], box[2], box[3]] = [Math.min(box[0], a), Math.min(box[1], b), Math.max(box[2], a + 1), Math.max(box[3], b + 1)];
      }
    return { size: [w, h], corners: [point(0, 0), point(w - 1, 0), point(0, h - 1), point(w - 1, h - 1)], clear, box };
  }, src);
const BLACK = [0, 0, 0, 255];

for (const base of ["", "/demo"]) {
  test(`the icon is on black on a Home Screen, and alone in a tab (${base || "/"})`, async ({ page }) => {
    await page.goto(`${s.origin}${base}/signin`);
    const touch = await look(page, (await page.locator('link[rel="apple-touch-icon"]').getAttribute("href"))!);
    expect(touch).toMatchObject({ size: [180, 180], corners: [BLACK, BLACK, BLACK, BLACK], clear: 0 });

    const manifest = await (await page.request.get(`${s.origin}${await page.locator('link[rel="manifest"]').getAttribute("href")}`)).json();
    expect(manifest.icons.map((i: { sizes: string; purpose: string }) => [i.sizes, i.purpose])).toEqual([["192x192", "any"], ["512x512", "any"], ["512x512", "maskable"]]);
    for (const i of manifest.icons) {
      const is = await look(page, i.src);
      expect(is).toMatchObject({ corners: [BLACK, BLACK, BLACK, BLACK], clear: 0 });
      expect(is.size.join("x")).toBe(i.sizes);
      // the longer side of the mark: 435 of the drawing's 512, and the drawing 84 or 66 % of the square
      const long = Math.max(is.box[2] - is.box[0], is.box[3] - is.box[1]) / is.size[0];
      expect(Math.abs(long - (435 / 512) * (i.purpose === "any" ? 0.84 : 0.66))).toBeLessThan(0.012);
      // a circle of 80 % of the width, which is what a launcher may leave, cuts nothing of the maskable one
      if (i.purpose === "maskable") for (const [a, b] of [[0, 1], [2, 1], [0, 3], [2, 3]]) expect(Math.hypot(is.box[a] / 512 - 0.5, is.box[b] / 512 - 0.5)).toBeLessThan(0.4);
    }

    const tabs = await page.locator('link[rel="icon"]').evaluateAll((all) => all.map((e) => [e.getAttribute("media"), e.getAttribute("href")!]));
    expect(tabs.map(([media]) => media)).toEqual(["(prefers-color-scheme: light)", "(prefers-color-scheme: dark)"]);
    for (const [, src] of tabs) {
      const is = await look(page, src!);
      expect(is.size).toEqual([64, 64]);
      for (const c of is.corners) expect(c[3]).toBe(0);
      expect(is.box[3] - is.box[1]).toBeGreaterThanOrEqual(57);
    }
  });
}
