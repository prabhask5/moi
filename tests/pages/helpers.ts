// A fixture server with the connector on, answered by `moi mcp serve --here`, a virtual passkey in
// Chrome, and an MCP client: what the pages' tests drive. ARCHITECTURE.md § The connector (Testing).
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { BrowserContext, Page } from "@playwright/test";

export const ROOT = resolve(__dirname, "../..");
const FIXTURE = join(ROOT, "tests/fixtures/hosts/atlas");
const BINARY = process.env.MOI_BIN ?? join(ROOT, "target/debug/moi");

function port(): Promise<number> {
  return new Promise((ok) => {
    const s = createServer();
    s.listen(0, "127.0.0.1", () => {
      const p = (s.address() as { port: number }).port;
      s.close(() => ok(p));
    });
  });
}

export class Server {
  origin = "";
  overlay = "";
  env: NodeJS.ProcessEnv = {};
  private proc?: ChildProcess;

  static async start(extra = ""): Promise<Server> {
    const s = new Server();
    s.overlay = mkdtempSync(join(tmpdir(), "moi-pages-"));
    mkdirSync(join(s.overlay, "etc/moi"), { recursive: true });
    const config = readFileSync(join(FIXTURE, "root/etc/moi/moi.toml"), "utf8");
    writeFileSync(join(s.overlay, "etc/moi/moi.toml"), `${config}\n[app]\nenabled = true\nhostname = "moi.example.com"\n[mcp]\nenabled = true\n${extra}`);
    const p = await port();
    s.origin = `http://localhost:${p}`;
    s.env = { ...process.env, MOI_ROOT: FIXTURE, MOI_ROOT_OVERLAY: s.overlay };
    s.proc = spawn(BINARY, ["mcp", "serve", "--listen", `127.0.0.1:${p}`, "--here", s.origin], { env: s.env, stdio: "ignore" });
    for (let i = 0; i < 200; i++) {
      try {
        if ((await fetch(`${s.origin}/health`)).ok) break;
      } catch {
        await new Promise((r) => setTimeout(r, 25));
      }
    }
    return s;
  }

  moi(...args: string[]): string {
    return spawnSync(BINARY, args, { env: this.env, encoding: "utf8" }).stdout;
  }

  setupLink(): string {
    return this.moi("mcp", "passkey").split("/setup/")[1].split(/\s/)[0];
  }

  stop() {
    this.proc?.kill();
    rmSync(this.overlay, { recursive: true, force: true });
  }
}

const b64url = (b: Buffer) => b.toString("base64url");

/** An MCP client, as Claude or ChatGPT is one. */
export class App {
  client = "";
  redirect = "https://claude.example/api/mcp/auth_callback";
  verifier = b64url(randomBytes(48));
  challenge = b64url(createHash("sha256").update(this.verifier).digest());
  token = "";
  refresh = "";
  private id = 1;

  constructor(private s: Server, public name = "Claude") {}

  async signUp() {
    const r = await fetch(`${this.s.origin}/oauth/register`, { method: "POST", body: JSON.stringify({ client_name: this.name, redirect_uris: [this.redirect] }) });
    this.client = (await r.json()).client_id;
    return this;
  }

  authorizeUrl(): string {
    const q = new URLSearchParams({ response_type: "code", client_id: this.client, redirect_uri: this.redirect, code_challenge: this.challenge, code_challenge_method: "S256", state: "st8", scope: "moi" });
    return `${this.s.origin}/oauth/authorize?${q}`;
  }

  async swap(redirected: string) {
    const code = new URL(redirected).searchParams.get("code")!;
    const body = new URLSearchParams({ grant_type: "authorization_code", code, redirect_uri: this.redirect, client_id: this.client, code_verifier: this.verifier });
    const t = await (await fetch(`${this.s.origin}/oauth/token`, { method: "POST", body, headers: { "content-type": "application/x-www-form-urlencoded" } })).json();
    this.token = t.access_token;
    this.refresh = t.refresh_token;
  }

  async rpc(method: string, params: object = {}) {
    const r = await fetch(`${this.s.origin}/mcp`, { method: "POST", headers: { authorization: `Bearer ${this.token}`, "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: ++this.id, method, params }) });
    return { status: r.status, body: r.status === 202 ? null : await r.json() };
  }

  async call(tool: string, args: object) {
    return (await this.rpc("tools/call", { name: tool, arguments: args })).body.result;
  }
}

/** The title of the page that is there, not of one on its way out. */
export const title = (page: Page) => page.locator("#main .body:not(.leave) h1");

/** What the page's prints show: `picture inks` for each that can be seen. */
export const prints = (page: Page) => page.evaluate(() => [...document.querySelectorAll<HTMLElement>("#main>.series>canvas")].filter((c) => c.clientWidth).map((c) => `${c.dataset.n} ${c.dataset.v}`));

/** A virtual passkey that verifies who holds it, as Face ID does. */
export async function passkey(context: BrowserContext, page: Page) {
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
}

/** The board's look-alike fonts in place of Apple's, so pictures are the same on any machine. */
export async function boardFonts(page: Page) {
  const font = (pkg: string, file: string) => join(__dirname, "node_modules/@fontsource", pkg, "files", file);
  const faces = [
    ["NY", "newsreader", "newsreader-latin-600-normal.woff2", 600, "normal"],
    ["NY", "newsreader", "newsreader-latin-400-normal.woff2", 400, "normal"],
    ["NY", "newsreader", "newsreader-latin-600-italic.woff2", 600, "italic"],
    ["NY", "newsreader", "newsreader-latin-400-italic.woff2", 400, "italic"],
    ["NY", "newsreader", "newsreader-latin-700-normal.woff2", 800, "normal"],
    ["SF", "inter", "inter-latin-400-normal.woff2", 400, "normal"],
    ["SF", "inter", "inter-latin-500-normal.woff2", 500, "normal"],
    ["SF", "inter", "inter-latin-600-normal.woff2", 600, "normal"],
    ["SF", "inter", "inter-latin-700-normal.woff2", 700, "normal"],
    ["MO", "jetbrains-mono", "jetbrains-mono-latin-400-normal.woff2", 400, "normal"],
  ] as const;
  await page.route("**/__fonts/**", (route) => {
    const name = route.request().url().split("/__fonts/")[1];
    const f = faces.find((x) => x[2] === name)!;
    route.fulfill({ body: readFileSync(font(f[1], f[2])), contentType: "font/woff2" });
  });
  await page.route("**/assets/moi.css*", async (route) => {
    const r = await route.fetch();
    const css = faces.map(([fam, , file, w, st]) => `@font-face{font-family:'${fam}';src:url(/__fonts/${file});font-weight:${w};font-style:${st}}`).join("") + (await r.text()).replace(/--serif:[^;]+;/, "--serif:NY,serif;").replace(/--sans:[^;]+;/, "--sans:SF,sans-serif;").replace(/--mono:[^;]+;/, "--mono:MO,monospace;");
    route.fulfill({ response: r, body: css, headers: { ...r.headers(), "content-type": "text/css" } });
  });
}

/** The user's first passkey, from the one-time link, then an app given a grant of `level`. */
export async function signedIn(page: Page, context: BrowserContext, s: Server, level = "write") {
  await passkey(context, page);
  await page.goto(`${s.origin}/setup/${s.setupLink()}`);
  await page.click("[data-register]");
  await page.waitForURL(`${s.origin}/`);
  const app = await new App(s).signUp();
  let redirected = "";
  await page.route("https://claude.example/**", (route) => {
    redirected = route.request().url();
    route.fulfill({ body: "ok" });
  });
  await page.goto(app.authorizeUrl());
  await page.check(`input[name=level][value=${level}]`, { force: true });
  await page.click("button[value=allow]");
  await page.waitForURL((u) => u.hostname === "claude.example");
  await app.swap(redirected || page.url());
  return app;
}

/** Deny on the approval page: a phone asks why on a step of its own, a computer beside the question. */
export async function deny(page: Page, reason: string) {
  if (await page.locator("#why2").isVisible()) await page.fill("#why2", reason);
  else {
    await page.click(".answers button[value=deny]");
    await page.fill("#why", reason);
  }
  await page.locator("button[value=deny]").filter({ visible: true }).click();
}

/** A plan that waits for the user, applied: the approval's id. */
export async function waiting(app: App, command: string): Promise<string> {
  const plan = (await app.call("moi_plan", { command })).structuredContent.plan;
  const applied = await app.call("moi_apply", { plan: plan.id });
  return applied.structuredContent.waiting;
}

/** The moi PIN 246810, as `moi mcp pin` keeps it: that command needs a terminal. */
export const pin = (s: Server) => sql(s, "INSERT OR REPLACE INTO mcp_secrets (name, value) VALUES ('pin', '$argon2id$v=19$m=65536,t=3,p=1$MDEyMzQ1Njc4OWFiY2RlZg$PkA3UPgnC/4bRcK0twVtkUk5lf9oEbVrLniIviP3fEE')");

/** Change a row of the server's moi.db, as time or another hand would: an approval that ran out. */
export function sql(s: Server, statement: string) {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const { DatabaseSync } = require("node:sqlite");
  const db = new DatabaseSync(join(s.overlay, "var/lib/moi/moi.db"));
  // the server writes it too
  db.exec("PRAGMA busy_timeout = 5000");
  db.exec(statement);
  db.close();
}
