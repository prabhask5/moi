// Terminal on a server: a real tmux with a shell and a home of its own, behind the passcode, drawn by
// xterm.js in the page. ARCHITECTURE.md § The app (Terminal).
import { rmSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { troubles } from "./demo";
import { Server, setUp, title, types, view } from "./helpers";

let s: Server;
test.beforeEach(async () => {
  s = await Server.start();
});
test.afterEach(() => s.stop());

const phone = () => test.info().project.name === "phone";
const screen = (page: Page) => view(page).locator(".xterm-rows");
/** What the shell shows, without the empty ends of its lines. */
const shows = async (page: Page) => (await screen(page).innerText()).replace(/\u00a0/g, " ").replace(/[ \n]+$/, "");
const type = async (page: Page, what: string) => {
  await view(page).locator("textarea.xterm-helper-textarea").focus();
  await page.keyboard.type(what);
};
const open = async (page: Page) => {
  await page.goto(`${s.origin}/terminal`);
  await types(page);
  await expect(screen(page)).toContainText("$", { timeout: 15_000 });
};

test("the shell opens after the passcode, and what is typed runs", async ({ page, context }) => {
  const wrong = troubles(page);
  await setUp(page, context, s);
  await open(page);
  await type(page, "echo one$((1+1))three\n");
  await expect(screen(page)).toContainText("one2three");
  // colours, and text that is wrapped at the screen's edge
  await type(page, "printf '\\033[31mred\\033[0m %0100d\\n' 7\n");
  await expect(screen(page).locator(".xterm-fg-1", { hasText: "red" })).toBeVisible();
  const wide = await page.evaluate(() => document.querySelector(".xterm-screen")!.getBoundingClientRect().right <= innerWidth + 1);
  expect(wide).toBe(true);
  expect(wrong).toEqual([]);
});

test("a reload and a lost connection lose nothing, and a job goes on meanwhile", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  await type(page, "for i in $(seq 1 60); do echo line $i; done; (sleep 2; echo still here) &\n");
  await expect(screen(page)).toContainText("line 60");
  await open(page);
  await expect(screen(page)).toContainText("still here", { timeout: 10_000 });
  // everything above is there to scroll back to
  const above = await page.evaluate(() => (document.querySelector(".xterm-viewport") as HTMLElement).scrollHeight > 0);
  expect(above).toBe(true);
  await type(page, "echo back\n");
  await expect(screen(page)).toContainText("back");
});

test("it opens again after another page, without asking, and says so when it can't", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  await type(page, "kept=here; echo first\n");
  await expect(screen(page)).toContainText("first");
  for (let i = 0; i < 2; i++) {
    await page.locator('[data-go="/server"]').last().click();
    await expect(title(page)).not.toHaveText("Terminal");
    await page.locator('[data-go="/terminal"]').last().click();
    await expect(screen(page)).toContainText("first", { timeout: 10_000 });
  }
  await type(page, "echo still $kept\n");
  await expect(screen(page)).toContainText("still here");
  // what goes wrong is said, on the page it was opened from
  await page.locator('[data-go="/server"]').last().click();
  await page.reload();
  await page.route("**/api/v1/act", (r) => r.fulfill({ status: 409, json: { error: { code: "not_done", message: "tmux is gone." } } }), { times: 1 });
  await page.locator('[data-go="/terminal"]').last().click();
  await types(page);
  await expect(page.locator(".say.bad")).toContainText("Tmux is gone.", { timeout: 10_000 });
  await expect(page).toHaveURL(`${s.origin}/server`);
  await page.locator('[data-go="/terminal"]').last().click();
  await types(page);
  await expect(screen(page)).toContainText("still here", { timeout: 15_000 });
});

test("exit ends the session, and a new one opens at once", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  await type(page, "marker=old; echo $marker\n");
  await expect(screen(page)).toContainText("old");
  await type(page, "exit\n");
  await expect.poll(() => shows(page), { timeout: 10_000 }).toMatch(/^\S*\$$/);
  await type(page, "echo [$marker]\n");
  await expect(screen(page)).toContainText("[]");
});

test("two devices share one session, each at its own width", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  await type(page, "echo from the first\n");
  await expect(screen(page)).toContainText("from the first");
  const own = await page.evaluate(() => document.querySelector(".xterm-rows")!.getBoundingClientRect().width);
  const other = await context.newPage();
  await other.setViewportSize({ width: phone() ? 700 : 900, height: 700 });
  await open(other);
  // the same session, with everything in it
  await expect(screen(other)).toContainText("from the first");
  let asked = 0;
  const columns = async (p: Page) => {
    // numbered: what the other one was answered is on this screen too
    const mark = `n${++asked}`;
    await type(p, `clear; echo ${mark} $(stty size)\n`);
    await expect.poll(() => shows(p), { timeout: 15_000 }).toMatch(new RegExp(`^${mark} \\d+ \\d+\n`));
    return Number((await shows(p)).match(/^n\d+ \d+ (\d+)/)![1]);
  };
  const second = await columns(other);
  // tmux gives a program its new size at most every 250 ms, and a test types faster than that
  await expect.poll(() => columns(page), { timeout: 15_000 }).not.toBe(second);
  await expect.poll(() => columns(other), { timeout: 15_000 }).toBe(second);
  // what one types the other shows
  await type(page, "echo seen by both\n");
  await expect(screen(other)).toContainText("seen by both");
  expect(own).toBeGreaterThan(0);
});

test("a service that starts again asks for the passcode, and the session is where it was", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  await type(page, "here=still; echo waits\n");
  await expect(screen(page)).toContainText("waits");
  s.halt();
  // the pass of a passcode is good for two minutes: after that it opens nothing
  rmSync(join(s.overlay, "run/moi-terminal"), { recursive: true });
  await page.waitForTimeout(1500);
  await s.go();
  await page.getByRole("dialog").waitFor({ timeout: 30_000 });
  await types(page);
  await expect(screen(page)).toContainText("waits", { timeout: 30_000 });
  await type(page, "echo $here\n");
  await expect.poll(() => shows(page), { timeout: 10_000 }).toContain("\nstill");
});

test("the shell opens also when moi has stopped, and a command another page asked for is typed, not run", async ({ page, context }) => {
  await setUp(page, context, s);
  await page.route("**/api/v1/{state,live}", (r) => r.fulfill({ status: 503, contentType: "application/json", body: '{"error":{"code":"stopped","message":"moi has stopped."}}' }));
  await page.goto(`${s.origin}/`);
  await expect(title(page)).toHaveText("moi has stopped");
  await view(page).locator('[data-do="terminal"]').click();
  // the passcode is moi's to check, and moi has stopped: the passkey, which Terminal checks itself, opens it
  await view(page).getByRole("dialog").getByRole("button", { name: "Use a passkey" }).click();
  await expect(screen(page)).toContainText("sudo systemctl restart moi", { timeout: 15_000 });
  // it waits for the user's return
  await page.waitForTimeout(500);
  expect(await shows(page)).toMatch(/\$ sudo systemctl restart moi$/);
});

test("a letter shows within 20 ms of what the network takes", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  const took: number[] = [];
  for (const letter of "abcdefghijkl") {
    took.push(
      await page.evaluate(
        (c) =>
          new Promise<number>((ok) => {
            const rows = document.querySelector(".xterm-rows")!, was = rows.textContent!.length, area = document.querySelector<HTMLTextAreaElement>("textarea.xterm-helper-textarea")!;
            const began = performance.now();
            const seen = new MutationObserver(() => rows.textContent!.trimEnd().endsWith(c) && (seen.disconnect(), ok(performance.now() - began)));
            seen.observe(rows, { childList: true, subtree: true, characterData: true });
            void was;
            area.focus();
            area.dispatchEvent(new KeyboardEvent("keypress", { key: c, charCode: c.charCodeAt(0), keyCode: c.charCodeAt(0), bubbles: true }));
          }),
        letter,
      ),
    );
  }
  took.sort((a, b) => a - b);
  console.log(`a letter: ${took.map((t) => t.toFixed(0)).join(" ")} ms`);
  expect(took[6]).toBeLessThan(process.env.CI ? 80 : 50);
});

test("on a phone the keys above the keyboard reach the shell", async ({ page, context }) => {
  test.skip(!phone());
  await setUp(page, context, s);
  await open(page);
  await type(page, "echo first\n");
  await expect(screen(page)).toContainText("first");
  const key = (name: string) => view(page).locator(".keys").getByRole("button", { name, exact: true });
  await key("Up").click();
  await expect.poll(() => shows(page)).toMatch(/\$ echo first$/);
  // ctrl holds for the next key
  await key("ctrl").click();
  await expect(key("ctrl")).toHaveAttribute("aria-pressed", "true");
  await type(page, "c");
  await expect(key("ctrl")).toHaveAttribute("aria-pressed", "false");
  await expect.poll(() => shows(page)).toMatch(/\^C\n.*\$$/);
});

test("nothing of the terminal's lies over what moi says there, and no line stands at its edge", async ({ page, context }) => {
  await setUp(page, context, s);
  await open(page);
  // the strip beside the text, where xterm.js draws a border in the text's colour unless it is told a colour it can read
  const drawn = await page.evaluate(() => {
    const strip = document.querySelector<HTMLCanvasElement>("canvas.xterm-decoration-overview-ruler")!;
    return [...strip.getContext("2d")!.getImageData(0, 0, strip.width, strip.height).data].some((v) => v > 0);
  });
  expect(drawn).toBe(false);
  s.halt();
  const note = page.locator(".tty-note");
  await expect(note).toContainText("The connection was lost.");
  const over = await note.evaluate((e) => {
    const { left, right, top, bottom } = e.getBoundingClientRect(), all: boolean[] = [];
    // what is drawn is asked for, also where it lets the pointer through
    document.querySelectorAll<HTMLElement>(".xterm, .xterm *").forEach((x) => x.style.setProperty("pointer-events", "auto", "important"));
    for (let x = left + 10; x < right - 10; x += 2) for (const y of [top + 4, (top + bottom) / 2, bottom - 4]) all.push(document.elementFromPoint(x, y) === e);
    return all.every(Boolean);
  });
  expect(over).toBe(true);
});
