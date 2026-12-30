// Every page with a server that has hundreds of things with very long names, and with one that has nothing yet: at
// each size, and with large text, all of it stays inside the page and inside its card, and no word is one of the
// code's own. The worlds are set on the demo's invented server. ARCHITECTURE.md § The app.
import { expect, test } from "@playwright/test";
import { Server } from "./helpers";

const PAGES = ["/", "/apps", "/apps/media", "/server", "/server/metrics", "/server/backups", "/server/logs", "/server/secrets", "/server/secrets/github", "/server/adguard", "/server/devbox", "/mcp-sessions", "/mcp-sessions/laptop/writes", "/approve/photos", "/settings", "/settings/passcode", "/settings/devices", "/settings/tokens", "/settings/notifications", "/settings/links", "/settings/about"];
/** Width, height, how much larger the text is. */
const SIZES: Record<string, [number, number, number][]> = {
  phone: [[320, 568, 1], [402, 874, 1], [440, 956, 1.5]],
  computer: [[820, 1180, 1], [1000, 700, 1], [1440, 900, 1], [2200, 1200, 1]],
};
/** What each world changes on the invented server, run in the page. */
const WORLDS: Record<string, string> = {
  hard: `(W) => {
    const N = ["Донна-Мария's überlanger Dokumentenverwaltungsdienst für die ganze Familie", "👩‍👩‍👧‍👦 Fotos 🏝️", "مكتبة الصور العائلية", "distributed_stock_exchange_matching_engine_growth_1", "x", "日本語の名前がとても長いアプリケーション", "<b>bold</b> & 'quotes' \\"x\\""];
    const L = "connect ECONNREFUSED 172.18.0.4:80 while asking http://a-very-long-container-name-that-nobody-shortened.internal.example.com:8080/api/v1/health?with=parameters after 10000 ms";
    const base = W.apps[0], at = W.apps[1];
    W.apps = Array.from({ length: 220 }, (_, i) => ({ ...(i % 9 ? at : base), id: i ? "a" + i : "media", name: N[i % N.length] + (i > 6 ? " " + i : ""), order: i, address: i % 3 ? "a-very-long-name-for-an-app-" + i + ".some-subdomain.example.com" : null, state: ["up", "down", "stopped", "wait", "up"][i % 5], why: L, down_note: L, version: i % 2 ? "2026.12.30-nightly-build.4711+sha.0123456789abcdef" : null, next: i % 4 ? null : "2027.01.01-rc.1", memory: [0, 0.0004, 1.6, 127.9][i % 4], cpu: [0, 0.04, 99.9, 1600][i % 4] }));
    W.needs = [...W.needs, ...Array.from({ length: 30 }, (_, i) => ({ id: "n" + i, kind: "down", app: "a" + (i + 1), title: N[i % N.length], since: 1798100000 - i * 86400, why: L }))];
    W.lately = Array.from({ length: 40 }, (_, i) => ({ icon: "safe", inks: "h", what: N[i % N.length], at: 1798100000 - i * 9000, note: L }));
    W.mcp.grants = Array.from({ length: 30 }, (_, i) => ({ id: i ? "g" + i : "laptop", name: N[i % N.length], level: ["read", "plan", "write", "exec"][i % 4], until: 1798100000 + i * 86400 }));
    W.mcp.calls = Array.from({ length: 200 }, (_, i) => ({ id: "c" + i, icon: "tag", inks: "a", command: "docker exec " + L, at: 1798100000 - i * 60, who: N[i % N.length], note: L }));
    W.logs.changes = Array.from({ length: 300 }, (_, i) => ({ id: "c" + i, icon: "sign", inks: "a", what: N[i % N.length] + " " + L, why: L, before: L, after: L, at: 1798100000 - i * 60, who: N[i % N.length], undo: i % 2 ? "c41d" : null }));
    W.logs.jobs = Array.from({ length: 30 }, (_, i) => ({ name: N[i % N.length], at: 1798100000, note: L, ok: !!(i % 2) }));
    W.secrets.list = Array.from({ length: 40 }, (_, i) => ({ ...W.secrets.list[0], id: i ? "s" + i : "github", name: N[i % N.length], used_by: L, state: i % 3 ? "works" : "refused" }));
    W.metrics.by_memory = W.metrics.by_cpu = W.apps.map((a) => [a.name, a.memory]);
    W.metrics.disks = Array.from({ length: 12 }, (_, i) => ({ name: N[i % N.length], used: 9.9e13, size: 1e14 }));
    W.metrics.checks = W.backups.checks = W.devbox.checks = Array.from({ length: 12 }, (_, i) => ({ name: N[i % N.length], says: L, state: i % 2 ? "up" : "down", why: L, up: 0.123456 }));
    W.backups.failed = { title: L, says: L, done: 2, steps: [N[0], N[1], "To Cloudflare", "Cleaned up"].map((name) => ({ name, note: L })) };
    W.backups.runs = Array.from({ length: 60 }, (_, i) => ({ at: 1798100000 - i * 86400, size: 1.2e12, took: 28000 }));
    W.adguard.most = N.map((n, i) => [L.slice(0, 60 + i * 9).replace(/ /g, "."), 99999999]); W.adguard.questions = 123456789; W.adguard.blocked = 98765432;
    for (const k of ["devices", "tokens", "links", "passkeys", "ringing"]) W.settings[k] = Array.from({ length: 30 }, (_, i) => ({ ...W.settings[k][Math.min(i, W.settings[k].length - 1)], id: k + i, name: N[i % N.length] }));
    W.devbox.names = [L.slice(60, 130), "b.example.com"]; W.devbox.version = "2026.12.30-nightly.4711";
    Object.assign(W.needs[0], { title: "Remove " + N[3] + "?", asks: "Remove " + N[3] + "?", who: N[0], command: "route remove " + L });
  }`,
  empty: `(W) => {
    W.needs = []; W.apps = []; W.lately = []; W.mcp.grants = []; W.mcp.windows = []; W.mcp.calls = []; W.logs.changes = []; W.logs.jobs = []; W.logs.today = 0; W.logs.more = false;
    W.secrets.list = []; W.metrics.by_memory = W.metrics.by_cpu = []; W.metrics.disks = []; W.metrics.checks = []; W.metrics.source = null; W.backups = { last: null, size: null, databases: 0, away: false, kept: null, next: null, running: null, failed: null, runs: [], checks: [] };
    W.numbers = { mem: null, mem_max: null, cpu: null, cores: null, heat: null, disk: null, swap: null, swap_max: null };
    W.adguard.most = []; W.adguard.blocked = 0; W.adguard.questions = 0; W.adguard.checks = []; W.devbox.checks = []; W.settings.tokens = []; W.settings.links = []; W.settings.passkeys = []; W.settings.ringing = []; W.settings.here_rings = false; W.settings.none_rings = true;
  }`,
};

/** What runs out of the page, of its card or of its button, and what no person should read. Run in the page. */
const amiss = () => {
  const out = new Set<string>(), v = [...document.querySelectorAll("#stage .view")].at(-1);
  if (!v) return ["no page"];
  const says = (e: Element) => `${e.tagName.toLowerCase()}.${e.className} "${(e.textContent || "").trim().slice(0, 40)}"`;
  for (const e of v.querySelectorAll<HTMLElement>("*")) {
    // prints run off the page on purpose
    if (e.closest("svg, canvas, .series, .xterm") || !e.getClientRects().length) continue;
    const r = e.getBoundingClientRect(), card = e.closest(".card");
    if (r.right > innerWidth + 1 && getComputedStyle(e).position !== "fixed") out.add(`out of the page: ${says(e)}`);
    if (card && card !== e && e.textContent?.trim() && r.right > card.getBoundingClientRect().right + 1) out.add(`out of its card: ${says(e)}`);
    // the way back is wider than its words on purpose: a finger finds it
    if (e.matches("button:not(.hb, .back), a:not(.hb, .back), .chip") && e.scrollWidth > e.clientWidth + 1) out.add(`out of its button: ${says(e)}`);
    if ([...e.childNodes].some((n) => n.nodeType === 3 && /undefined|NaN|\bnull\b|\[object|Infinity/.test(n.textContent!))) out.add(`not for reading: ${says(e)}`);
  }
  return [...out];
};

for (const [name, set] of Object.entries(WORLDS))
  test(`a server with ${name === "hard" ? "hundreds of things and very long names" : "nothing yet"}: every page holds it`, async ({ browser }) => {
    test.setTimeout(180_000);
    const project = test.info().project.name, phone = project === "phone";
    test.skip(!SIZES[project], "one phone and one computer have every size");
    const s = await Server.start("demo = true\n"), wrong: string[] = [];
    try {
      for (const [width, height, text] of SIZES[project]) {
        const context = await browser.newContext({ viewport: { width, height }, isMobile: phone, hasTouch: phone, reducedMotion: "reduce" });
        const page = await context.newPage();
        page.on("pageerror", (e) => wrong.push(`${width}: ${e.message}`));
        // the sign has been seen, and the code given
        await page.addInitScript(() => (sessionStorage.setItem("moi/demo:open", "1"), sessionStorage.setItem("moi/demo:dot", "1")));
        await page.goto(`${s.origin}/demo/`);
        await expect(page.locator("#stage .view h1").last()).toBeVisible();
        for (const at of PAGES) {
          await page.evaluate(`import(document.querySelector("script[type=module]").src.replace(/app\\.js$/, "demo.js")).then(async (demo) => {
            document.documentElement.style.setProperty("--t", "${text}px");
            document.documentElement.classList.toggle("big", ${text > 1.2});
            await demo.stands({ at: ${JSON.stringify(at)}, set: ${set} });
            await new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok)));
          })`);
          wrong.push(...(await page.evaluate(amiss)).map((w) => `${width}×${height} ${at}: ${w}`));
          if (process.env.MOI_LOOK) await page.screenshot({ path: `${process.env.MOI_LOOK}/${name}-${width}${at.replace(/\//g, "_")}.png` });
        }
        await context.close();
      }
    } finally {
      await s.stop();
    }
    expect(wrong).toEqual([]);
  });
