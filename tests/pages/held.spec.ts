// What stays as it is while something else moves: a message, a choice, the place on a page, where the keyboard is.
// On the demo's invented server, at the size of each project. ARCHITECTURE.md § The app.
import { expect, test, type Page } from "@playwright/test";
import { open } from "./demo";
import { Server } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start("demo = true\n");
});
test.afterEach(() => s.stop());

/** The demo on a page, with nothing of its own over it. */
const at = async (page: Page, where: string, set = "() => {}", J = "{}") => {
  await open(page.context(), page, s, "/");
  await page.evaluate(
    `import(document.querySelector('script[type=module]').src.replace(/app\\.js$/, 'demo.js')).then(async (d) => {
      const h = (window.h = await d.stands({ ...${J}, at: ${JSON.stringify(where)}, set: ${set} }));
      sessionStorage.setItem("moi/demo:home", "1");
      return true;
    })`,
  );
  await page.locator(".view:last-of-type h1").first().waitFor();
};
const digits = async (page: Page) => {
  for (const d of "402711") await page.locator(`[data-pad="${d}"]`).last().dispatchEvent("pointerdown", { button: 0, bubbles: true });
};

test("a message can be read and pressed as long with Reduce Motion as without", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await at(page, "/");
  await page.locator('[data-do="link"]').last().click();
  const undo = page.locator(".say .do");
  await undo.waitFor();
  await page.waitForTimeout(2500);
  await expect(undo).toBeVisible();
});

test("the hours that were chosen are still chosen after Not yet, and then they count", async ({ page }) => {
  await at(page, "/approve/photos");
  await page.getByRole("button", { name: "4 h" }).click();
  await page.locator('[data-do="approve"]').click();
  await page.getByRole("button", { name: "Not yet" }).click();
  await expect(page.locator(".sheet")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "4 h" })).toHaveClass(/on/);
  await page.locator('[data-do="approve"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await digits(page);
  await expect(page.locator(".view:last-of-type")).toContainText("photos.example.com is gone", { timeout: 15_000 });
  await expect(page.locator("#stage, #rail").getByText(/writes · /).first()).toBeAttached();
});

test("what was approved is on every page that tells of it", async ({ page }) => {
  await at(page, "/approve/photos", "(W) => (W.mcp.windows = [])");
  await page.locator('[data-do="approve"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await digits(page);
  await expect(page.locator(".view:last-of-type")).toContainText("photos.example.com is gone", { timeout: 15_000 });
  const view = page.locator(".view:last-of-type");
  await page.evaluate("h.open('/server/logs')");
  await expect(view).toContainText("DNS record: photos.example.com → none");
  await page.evaluate("h.open('/apps/photos')");
  await expect(view).not.toContainText("photos.example.com");
  await page.evaluate("h.open('/')");
  await expect(view).toContainText("Uptime Kuma: Photos monitor → paused");
});

test("a message is never over a question of the page that came after it", async ({ page }) => {
  await at(page, "/settings/devices");
  await page.evaluate("h.open('/')");
  await page.locator('[data-do="link"]').last().click();
  await page.locator(".say .do").waitFor();
  await page.evaluate("document.querySelector('[data-go=\"/settings\"]').click()");
  await page.locator('[data-go="/settings/devices"]').last().click();
  await page.locator('[data-do="signout:all"]').click();
  await expect(page.locator(".sheet")).toBeVisible();
  await expect(page.locator(".say")).toBeHidden();
});

test("back is where it was left, by the browser and by the page's own way back", async ({ page }) => {
  await at(page, "/apps");
  const down = () => page.evaluate(() => [...document.querySelectorAll(".view .scroll")].at(-1)!.scrollTop);
  const card = page.locator('.view:last-of-type [data-go="/apps/code"]').first();
  const phone = test.info().project.name === "phone", backs = [() => page.goBack()] as (() => Promise<unknown>)[];
  if (phone) backs.push(() => page.locator(".back").last().click());
  else await page.setViewportSize({ width: 1000, height: 600 });
  for (const back of backs) {
    // where it is when it is pressed: the click itself moves the page as far as it needs
    await page.waitForTimeout(400);
    await page.evaluate(() => addEventListener("pointerdown", () => (sessionStorage.was = [...document.querySelectorAll(".view .scroll")].at(-1)!.scrollTop), { capture: true, once: true }));
    await card.scrollIntoViewIfNeeded();
    await card.locator("b").first().click();
    const was = await page.evaluate(() => Number(sessionStorage.was));
    expect(was).toBeGreaterThan(40);
    await expect(page.locator(".view:last-of-type h1")).toHaveText("Code");
    await page.waitForTimeout(500);
    await back();
    await expect(page.locator(".view:last-of-type h1")).toContainText("down");
    await expect.poll(async () => Math.abs((await down()) - was)).toBeLessThan(8);
    await page.waitForTimeout(500);
  }
});

test("by the keyboard: a question that is put away gives back its button, and the address copies", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-write", "clipboard-read"]).catch(() => {});
  await at(page, "/apps/media");
  const mute = page.locator('[data-do="mute"]').last();
  await mute.focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".sheet")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".sheet")).toHaveCount(0);
  await expect(mute).toBeFocused();
  await page.evaluate("h.open('/mcp-sessions')");
  const address = page.locator('[data-do="copy:address"]').last();
  await address.focus();
  await expect(address).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator(".say, .view:last-of-type")).toContainText([/[Cc]opied/]);
});

test("what doesn't run has no numbers of now", async ({ page }) => {
  await at(page, "/apps/media");
  const view = page.locator(".view:last-of-type");
  await page.waitForTimeout(2600);
  for (const n of await view.locator(".graph .num, .graph .n").allTextContents()) expect(n).toContain("–");
  await page.evaluate("h.open('/server/metrics')");
  await expect(view).toContainText("media is not running");
  await expect(view).not.toContainText("34 of 34");
});

test("Metrics says the same number of now for every range", async ({ page }) => {
  await at(page, "/server/metrics");
  const memory = async () => Number(await page.locator(".view:last-of-type .graph .num").first().evaluate((e) => [...e.querySelectorAll("i")].map((i) => i.querySelector("b:last-child")!.textContent).join("")));
  await page.waitForTimeout(2500);
  const first = await memory();
  expect(first).toBeGreaterThan(1);
  for (const r of ["1 h", "7 d", "30 d"]) {
    await page.getByRole("button", { name: r, exact: true }).click();
    await page.waitForTimeout(1500);
    expect(Math.abs((await memory()) - first), `${r}: ${await memory()}, ${first} for 24 h`).toBeLessThan(0.8);
  }
});

test("a small phone and one on its side show what a question is about, and every key", async ({ page }) => {
  test.skip(test.info().project.name !== "phone", "a phone's sizes");
  await at(page, "/approve/photos");
  for (const [width, height] of [[320, 568], [874, 402], [402, 874]]) {
    await page.setViewportSize({ width, height });
    await page.evaluate("h.open('/approve/photos')");
    await page.waitForTimeout(400);
    const foot = await page.locator(".view:last-of-type .acts").evaluate((e) => e.getBoundingClientRect().top);
    const change = await page.locator(".view:last-of-type").getByText("Tunnel rule").evaluate((e) => e.getBoundingClientRect().bottom);
    expect(change, `the first change at ${width} × ${height}`).toBeLessThan(foot);
    await page.locator('[data-do="approve"]').click();
    await page.locator('[data-pad="0"]').waitFor();
    await page.waitForTimeout(500);
    for (const what of ["Not yet", "Delete"]) expect(await page.getByRole("button", { name: what }).evaluate((e) => e.getBoundingClientRect().bottom), `${what} at ${width} × ${height}`).toBeLessThan(height);
    await page.getByRole("button", { name: "Not yet" }).click();
    await expect(page.locator(".sheet")).toHaveCount(0);
  }
});

test("Apps counts what is up, and says what is not", async ({ page }) => {
  const well = "W.needs = [], Object.assign(W.apps[0], { state: 'up', since: null })";
  await at(page, "/apps", `(W) => { ${well}; W.apps[4].state = "stopped"; }`);
  const view = page.locator(".view:last-of-type");
  await expect(view.locator("h1")).toHaveText("5 of 6 are up");
  await expect(view).toContainText("Radio is stopped. 2 updates are ready");
  await page.evaluate("h.change((W) => (W.apps[5].state = 'unwatched'))");
  await expect(view.locator("h1")).toHaveText("4 of 6 are up");
  await expect(view).toContainText("1 is stopped, 1 is not watched.");
  await page.evaluate("h.change((W, now) => Object.assign(W.apps[1], { state: 'down', since: now - 600, why: 'It answers 502.', muted_until: now + 3000 }))");
  await expect(view).toContainText("It answers 502 since 09:31. Muted for 50 min.");
});

test("a session that ends takes its question with it", async ({ page }) => {
  await at(page, "/mcp-sessions");
  const view = page.locator(".view:last-of-type");
  await page.locator('[data-do="end:grant"][data-on="checks"]').click();
  await expect(page.locator('[data-do="end:grant"][data-on="checks"]')).toHaveCount(0);
  await page.evaluate("h.open('/')");
  await expect(view).not.toContainText("Remove photos");
  await page.evaluate("h.open('/approve/photos')");
  await expect(view.locator('[data-do="approve"]')).toHaveCount(0);
});

test("a journey that is stopped before its first page leaves a page", async ({ page }) => {
  await open(page.context(), page, s, "/server");
  await page.locator(".demo-sign .lists").click();
  await page.locator('.demo-list [data-j="1"]').click();
  const stop = page.getByRole("button", { name: "Stop the journey" });
  await stop.waitFor();
  await page.waitForTimeout(900);
  await stop.dispatchEvent("click");
  await expect(page.locator("#stage > .view:last-of-type h1")).toBeVisible({ timeout: 10_000 });
  await expect(page.locator(".opening")).toHaveCount(0);
});

test("a double tap does one thing, also with Reduce Motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await at(page, "/mcp-sessions");
  const ends = page.locator('.view:last-of-type [data-do="end:grant"]');
  await expect(ends).toHaveCount(3);
  await ends.first().dblclick({ delay: 20 });
  await page.waitForTimeout(700);
  await expect(ends).toHaveCount(2);
  await page.evaluate("h.open('/apps/media')");
  await page.locator('[data-do="restart"]').first().click();
  await page.waitForTimeout(500);
  await page.locator('[data-do="restart!"]').dblclick({ delay: 20 });
  await page.waitForTimeout(700);
  await expect(page.locator(".view:last-of-type h1")).toHaveText("Media");
});

test("the words of a No are still there after Back, and gone with the question", async ({ page }) => {
  test.skip(test.info().project.name !== "phone", "on a computer they are always there");
  await at(page, "/approve/photos");
  await page.locator('[data-do="denying"]').click();
  await page.locator("textarea").fill("Keep photos.");
  // a tap at once in the same place would be the second half of a double tap
  await page.waitForTimeout(400);
  await page.getByRole("button", { name: "Back" }).last().click();
  await expect(page.locator("textarea")).toHaveCount(0);
  await page.waitForTimeout(400);
  await page.locator('[data-do="denying"]').last().click();
  await expect(page.locator("textarea").last()).toHaveValue("Keep photos.");
});

test("a window is put away by its handle, and stays where it was pulled only a little", async ({ page }) => {
  test.skip(test.info().project.name !== "phone", "a computer's window has none");
  await at(page, "/apps/media");
  await page.locator('[data-do="restart"]').first().click();
  await page.waitForTimeout(700);
  const grip = (await page.locator(".sheet .grip").boundingBox())!, x = grip.x + grip.width / 2, y = grip.y + 2;
  const pull = async (far: number, steps: number) => {
    await page.mouse.move(x, y);
    await page.mouse.down();
    for (let i = 1; i <= steps; i++) await (page.mouse.move(x, y + (far * i) / steps), page.waitForTimeout(30));
    await page.mouse.up();
  };
  await pull(20, 8);
  await page.waitForTimeout(400);
  await expect(page.locator(".sheet")).toBeVisible();
  await pull(140, 8);
  await expect(page.locator(".sheet")).toHaveCount(0);
});

test("Home says that an app is down until it is up again, and the page of the last session doesn't jump", async ({ page }) => {
  await at(page, "/apps/media");
  await page.locator('[data-do="restart"]').first().click();
  await page.locator('[data-do="restart!"]').click();
  await page.waitForTimeout(700);
  await page.evaluate("h.open('/')");
  await expect(page.locator(".view:last-of-type")).toContainText("One app is down.");
  await page.evaluate("h.open('/mcp-sessions', (W) => (W.mcp.grants = W.mcp.grants.slice(0, 1)))");
  const art = page.locator(".view:last-of-type .series");
  await page.waitForTimeout(900);
  const tall = await art.evaluate((e) => e.getBoundingClientRect().height);
  const most = art.evaluate(
    (e) =>
      new Promise<number>((ok) => {
        let m = 0;
        const t = performance.now(), look = () => ((m = Math.max(m, e.getBoundingClientRect().height)), performance.now() - t < 1500 ? requestAnimationFrame(look) : ok(m));
        look();
      }),
  );
  await page.locator('[data-do="end:grant"]').click();
  expect(await most).toBeLessThan(tall + 2);
});

test("an undo in Logs puts it back on every page, and the tile of Metrics says what its page says", async ({ page }) => {
  await at(page, "/server/logs");
  const view = page.locator(".view:last-of-type");
  await page.locator('[data-do="undo"][data-on="8e02"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await digits(page);
  await expect(view).toContainText("undone", { timeout: 10_000 });
  await page.evaluate("h.open('/apps/notes')");
  await expect(view).toContainText("1.9 is ready, you have 1.8.");
  await page.evaluate("h.open('/server/metrics')");
  await page.waitForTimeout(5000);
  const now = Number(await view.locator(".graph .num").first().evaluate((e) => [...e.querySelectorAll("i")].map((i) => i.querySelector("b:last-child")!.textContent).join("")));
  await page.evaluate("h.open('/server')");
  const tile = Number.parseFloat((await view.locator('[data-go="/server/metrics"]').first().textContent())!.replace(/^[^\d]*/, ""));
  expect(Math.abs(tile - now), `${tile} on the tile, ${now} on the page`).toBeLessThan(0.4);
});

test("a passkey is offered only where there is one, and moi's own numbers have the last hour", async ({ page }) => {
  await at(page, "/server/metrics", "(W) => { W.settings.passkeys = []; W.metrics.source = 'moi'; }");
  for (const [name, off] of [["1 h", false], ["24 h", false], ["7 d", true], ["30 d", true]] as const) await expect(page.getByRole("button", { name, exact: true }))[off ? "toBeDisabled" : "toBeEnabled"]();
  await page.evaluate("h.open('/approve/photos')");
  await page.locator('[data-do="approve"]').click();
  await page.locator('[data-pad="4"]').waitFor();
  await expect(page.locator('[data-pad="passkey"]')).toHaveCount(0);
});

test("the bar of a journey can be read over Terminal", async ({ page }) => {
  await open(page.context(), page, s, "/server");
  await page.locator(".demo-sign .lists").click();
  await page.locator('.demo-list [data-j="4"]').click();
  await page.locator(".tty").waitFor({ timeout: 20_000 });
  const inks = () => page.evaluate(() => [getComputedStyle(document.querySelector(".journey .box")!).fill, getComputedStyle(document.querySelector(".journey .j-face")!).color]);
  const [ground, words] = await inks();
  expect(ground).not.toBe(words);
});

test("a stopped app is started, not restarted, and the offer to undo the stop goes", async ({ page }) => {
  await at(page, "/apps/radio");
  const view = page.locator(".view:last-of-type");
  await page.locator('[data-do="stop"]').click();
  await page.locator('[data-do="stop!"]').click();
  await expect(page.locator(".say .do")).toBeVisible();
  await page.evaluate("h.open('/apps', (W) => (W.needs = [], Object.assign(W.apps[0], { state: 'up', since: null })))");
  await page.locator('.card.app [data-do="start"]').click();
  await expect(view.locator("h1")).toHaveText("5 of 6 are up");
  await expect(view).toContainText("Radio is starting.");
  await expect(view).not.toContainText("Stopping it");
  await expect(page.locator(".say .do")).toHaveCount(0);
  await expect(view.locator("h1")).toHaveText("All 6 are up", { timeout: 10_000 });
  await page.waitForTimeout(1600);
  await page.evaluate("h.open('/server/logs')");
  await expect(view).toContainText("Radio started");
});

test("a question that ran out can't be answered any more", async ({ page }) => {
  await at(page, "/approve/photos");
  await page.evaluate("h.change((W, now) => (W.approval.until = W.needs.find((n) => n.id === 'photos').until = now + 2))");
  await expect(page.locator('[data-do="approve"]')).toHaveCount(0, { timeout: 10_000 });
  await page.evaluate("h.open('/')");
  await expect(page.locator(".view:last-of-type")).not.toContainText("Remove photos");
});

test("while a window asks, Tab stays in it", async ({ page }) => {
  await at(page, "/apps/media");
  await page.locator('[data-do="mute"]').last().click();
  await expect(page.locator(".sheet")).toBeVisible();
  for (let i = 0; i < 6; i++) {
    await page.keyboard.press(i < 4 ? "Tab" : "Shift+Tab");
    expect(await page.evaluate(() => !!document.activeElement!.closest(".sheet"))).toBe(true);
  }
});

test("Terminal is as it was left", async ({ page }) => {
  await at(page, "/", "() => {}", "{}");
  await page.locator('[data-go="/terminal"]:visible').first().click();
  if (await page.locator('[data-pad="4"]').waitFor({ timeout: 2500 }).then(() => true, () => false)) await digits(page);
  const rows = page.locator(".view:last-of-type .xterm-rows");
  await rows.waitFor();
  await page.waitForTimeout(1500);
  await page.evaluate("h.types('moi apps\\r')");
  await expect(rows).toContainText("radio.home");
  await page.locator('[data-go="/"]:visible').first().click();
  await expect(page.locator(".view:last-of-type h1")).toBeVisible();
  await page.locator('[data-go="/terminal"]:visible').first().click();
  await expect(rows).toContainText("radio.home", { timeout: 10_000 });
});

test("text never touches the box under it", async ({ page }) => {
  const between = (above: string, under: string) =>
    page.evaluate(([a, b]) => {
      const last = (s: string) => [...document.querySelectorAll(s)].at(-1)!;
      const range = document.createRange();
      range.selectNodeContents(last(a));
      return last(b).getBoundingClientRect().top - range.getBoundingClientRect().bottom;
    }, [above, under]);
  await at(page, "/", "(W) => { W.settings.passkeys = []; W.settings.passcode = null; }");
  await page.evaluate("h.signsOut()");
  await page.locator(".gate-pad .command").waitFor();
  expect(await between(".gate-pad .pad-line", ".gate-pad .command")).toBeGreaterThan(8);
  if (test.info().project.name === "phone") return;
  await page.setViewportSize({ width: 1000, height: 700 });
  await page.evaluate("h.open('/approve/photos', (W) => { W.settings.passcode = { digits: 6 }; })");
  await page.locator(".ask .why").waitFor();
  expect(await between(".ask > div:first-child p.over", ".ask .why")).toBeGreaterThan(8);
});

test("the second half of the tap that opens a window does nothing in it", async ({ page }) => {
  await at(page, "/apps/media");
  const restart = page.locator('[data-do="restart"]').first();
  const box = (await restart.boundingBox())!, x = box.x + box.width / 2, y = box.y + box.height / 2;
  await page.mouse.click(x, y);
  await page.waitForTimeout(120);
  await page.mouse.click(x, y);
  await page.waitForTimeout(800);
  await expect(page.locator(".sheet")).toBeVisible();
});

test("a message that is no longer true goes", async ({ page }) => {
  await at(page, "/apps");
  await page.locator('[data-do="mute"]').first().click();
  await page.getByRole("button", { name: "1 hour" }).click();
  await expect(page.locator(".say .do")).toBeVisible();
  await page.waitForTimeout(500);
  await page.locator('[data-do="ring"]').first().click();
  await expect(page.locator(".say .do")).toHaveCount(0);
});

test("a picture that waited is there again when it is over", async ({ page }) => {
  await at(page, "/server/devbox");
  const view = page.locator(".view:last-of-type"), cv = view.locator(".art canvas").first();
  const drawn = () => cv.evaluate((c: HTMLCanvasElement) => c.toDataURL());
  await page.waitForTimeout(1800);
  const was = await drawn();
  await view.locator('[data-do="devbox:update"]').click();
  await expect(view).toContainText("updated just now", { timeout: 15_000 });
  await expect.poll(drawn, { timeout: 5000 }).toBe(was);
  await page.waitForTimeout(1200);
  expect(await drawn()).toBe(was);
});

test("Update all stays away until all are done", async ({ page }) => {
  await at(page, "/apps", "(W) => (W.needs = [], Object.assign(W.apps[0], { state: 'up', since: null }))");
  const all = page.locator('[data-do="update:all"]');
  await all.click();
  await page.waitForTimeout(500);
  await page.evaluate(() => {
    const w = window as unknown as { back: boolean };
    const look = () => ((w.back ||= !!document.querySelector('.view:last-of-type [data-do="update:all"]')), requestAnimationFrame(look));
    look();
  });
  await expect(page.locator(".view:last-of-type")).toContainText("Everything is up to date", { timeout: 25_000 });
  expect(await page.evaluate(() => (window as unknown as { back: boolean }).back)).toBe(false);
});

test("Settings tells of the first link that ends, and who uses moi is who is there", async ({ page }) => {
  await at(page, "/settings", "(W) => { W.settings.links.unshift({ id: 'l2', made: 1798123200, until: W.settings.links[0].until + 1200, opened: 0 }); W.mcp.grants = W.mcp.grants.slice(2); }");
  const view = page.locator(".view:last-of-type");
  await expect(view).toContainText("2 open, the first ends in 39 min");
  await page.evaluate("h.open('/mcp-sessions')");
  await expect(view).toContainText("ChatGPT, with what you let it do.");
});

test("a graph draws only what moves, and looks as if all of it had been drawn", async ({ page }) => {
  await at(page, "/server/metrics");
  await page.locator(".graph:not(.waits)").first().waitFor();
  await page.waitForTimeout(2500);
  const is = await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "graph.js")).then(({ Graph }) => {
    const card = document.querySelector(".graph"), two = [0, 1].map(() => {
      const c = card.cloneNode(true);
      card.after(c);
      const g = new Graph(c, { max: 16, dec: 1, kind: "a" });
      g.wake = () => {};
      return g;
    });
    const was = Array.from({ length: 97 }, (_, i) => 0.3 + 0.2 * Math.sin(i / 7)), took = [0, 0];
    let differs = 0;
    const same = () => {
      const [a, b] = two.map((g) => g.cv.getContext("2d").getImageData(0, 0, g.cv.width, g.cv.height).data);
      // as it is seen: the colour of what is hardly there is hardly seen
      for (let i = 0; i < a.length; i++) {
        const o = i | 3;
        differs = Math.max(differs, i === o ? Math.abs(a[i] - b[i]) : Math.abs(a[i] * a[o] - b[i] * b[o]) / 255);
      }
    };
    two.forEach((g) => g.stands(was));
    let now = was;
    for (const last of [0.42, 0.36, 0.5, 0.44]) {
      now = [...now.slice(0, 96), last];
      two.forEach((g) => g.reads(now));
      const t0 = performance.now();
      two.forEach((g) => (g.moved = t0));
      for (let ms = 0; ms <= 640; ms += 16) {
        two[1].touched = true;
        two.forEach((g, i) => {
          const from = performance.now();
          g.step(t0 + ms);
          took[i] += performance.now() - from;
        });
        if (ms % 160 === 0) same();
      }
      same();
    }
    two.forEach((g) => g.el.remove());
    return { differs, share: took[0] / took[1] };
  })`) as { differs: number; share: number };
  // the edge of the second ink is rounded anew where it is cut: of 255, nobody sees it
  expect(is.differs).toBeLessThan(12);
  if (process.env.SAYS) console.log(is);
  expect(is.share).toBeLessThan(0.5);
});

test("a card stays as high while its app updates", async ({ page }) => {
  await at(page, "/apps");
  const card = page.locator('[data-k="app-photos"] .line'), high = () => card.evaluate((e) => e.getBoundingClientRect().height);
  const before = await high();
  await page.locator('[data-do="update"][data-on="photos"]').click();
  await expect(card).toContainText("updating");
  expect(Math.abs((await high()) - before)).toBeLessThan(1);
});

test("a wrong address has the places and what waits, and an empty field says so", async ({ page }) => {
  await at(page, "/");
  await page.goto(`${s.origin}/demo/nowhere`);
  await expect(page.locator(".view:last-of-type h1")).toHaveText("moi has no such page");
  const wide = test.info().project.name === "computer";
  await expect(page.locator(wide ? '#rail [data-go="/"]' : '.tabs [data-go="/"]').last()).toContainText("3");
  await at(page, "/server/secrets/github");
  await page.locator('[data-do="save"]').click();
  await expect(page.locator("[data-error]").last()).toHaveText("Type or paste the new one first.");
});

test("what is drawn stays as it was while nobody looks", async ({ page }) => {
  await at(page, "/server/metrics");
  await page.locator(".graph:not(.waits)").first().waitFor();
  await page.waitForTimeout(2500);
  /** The colours of a graph. */
  const inks = () => page.evaluate(() => {
    const c = document.querySelector<HTMLCanvasElement>(".view:last-of-type .graph canvas")!, d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data, n = [0, 0, 0];
    for (let i = 0; i < d.length; i += 4) for (let k = 0; k < 3; k++) n[k] += (d[i + k] * d[i + 3]) / 255;
    return n.map((v) => Math.round((10 * v) / d.length)).join(" ");
  });
  const hidden = (is: boolean) => page.evaluate((v) => {
    Object.defineProperty(document, "hidden", { value: v, configurable: true });
    Object.defineProperty(document, "visibilityState", { value: v ? "hidden" : "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  }, is);
  const day = await inks();
  await hidden(true);
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForTimeout(300);
  expect(await inks()).toBe(day);
  // back to day before anybody looked, as an iPhone does it: nothing was drawn anew
  await page.emulateMedia({ colorScheme: "light" });
  await hidden(false);
  expect(await inks()).toBe(day);
  // and where it is night by the time somebody looks, it is at once
  await hidden(true);
  await page.emulateMedia({ colorScheme: "dark" });
  await hidden(false);
  expect(await inks()).not.toBe(day);
});
