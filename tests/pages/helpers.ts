// A fixture server with the app and the connector on, answered by `moi app serve --here`, a virtual passkey
// in Chrome, and an MCP client: what the pages' tests drive. ARCHITECTURE.md § Testing.
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { BrowserContext, CDPSession, Page } from "@playwright/test";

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
  private port = 0;

  /** A server whose `[app]` holds `app` too. */
  static async start(app = ""): Promise<Server> {
    const s = new Server();
    s.overlay = mkdtempSync(join(tmpdir(), "moi-pages-"));
    mkdirSync(join(s.overlay, "etc/moi"), { recursive: true });
    const config = readFileSync(join(FIXTURE, "root/etc/moi/moi.toml"), "utf8");
    writeFileSync(join(s.overlay, "etc/moi/moi.toml"), `${config}\n[app]\nenabled = true\nhostname = "moi.example.com"\n${app}[mcp]\nenabled = true\n`);
    s.port = await port();
    s.origin = `http://localhost:${s.port}`;
    s.env = { ...process.env, MOI_ROOT: FIXTURE, MOI_ROOT_OVERLAY: s.overlay, MOI_FIXTURE_TMUX: "/usr/bin/tmux" };
    await s.go();
    return s;
  }

  /** Start moi, or start it again after `halt`: what it knows is in the overlay. */
  async go() {
    this.proc = spawn(BINARY, ["app", "serve", "--listen", `127.0.0.1:${this.port}`, "--here", this.origin], { env: this.env, stdio: "ignore" });
    for (let i = 0; i < 200; i++) {
      try {
        if ((await fetch(`${this.origin}/health`)).ok) break;
      } catch {
        await new Promise((r) => setTimeout(r, 25));
      }
    }
  }

  /** moi is gone: nothing answers at its address. */
  halt() {
    this.proc?.kill();
  }

  moi(...args: string[]): string {
    return spawnSync(BINARY, args, { env: this.env, encoding: "utf8" }).stdout;
  }

  setupLink(): string {
    return this.moi("app", "passcode").split("/setup/")[1].split(/\s/)[0];
  }

  stop() {
    this.halt();
    // the shell of Terminal's tests: tmux with a home of its own in the overlay
    spawnSync("/usr/bin/tmux", ["-L", "moi", "kill-server"], { env: { TMUX_TMPDIR: join(this.overlay, "shell") } });
    rmSync(this.overlay, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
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

/** The page that is there, not one on its way out. */
export const view = (page: Page) => page.locator("#stage > .view:not([inert])").last();
/** Its title. */
export const title = (page: Page) => view(page).getByRole("heading", { level: 1 });

/** A virtual passkey that verifies who holds it, as Face ID does; with those of `from`, another page, as a
    second device of the same user has them. */
export async function passkey(context: BrowserContext, page: Page, from?: Keys): Promise<Keys> {
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  const { authenticatorId } = await cdp.send("WebAuthn.addVirtualAuthenticator", { options: { protocol: "ctap2", transport: "internal", hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  if (from) {
    const { credentials } = await from.cdp.send("WebAuthn.getCredentials", { authenticatorId: from.authenticatorId });
    for (const credential of credentials) await cdp.send("WebAuthn.addCredential", { authenticatorId, credential });
  }
  return { cdp, authenticatorId };
}
export type Keys = { cdp: CDPSession; authenticatorId: string };

/** The passcode of the tests. */
export const PASSCODE = "402711";
/** Type it, or another one, on the keypad that is there. */
export async function types(page: Page, digits = PASSCODE) {
  const pad = page.locator(".pad-keys").last();
  await pad.locator('[data-pad="0"]').waitFor();
  for (const d of digits) await pad.locator(`[data-pad="${d}"]`).click();
}

/** The passcode, chosen with the one-time link; a passkey beside it, where it is wanted; and the app open. */
export async function setUp(page: Page, context: BrowserContext, s: Server, { key = true } = {}) {
  const keys = await passkey(context, page);
  await page.goto(`${s.origin}/setup/${s.setupLink()}`);
  // an iPhone starts with the Home Screen, where no test can go: its second step is the same page
  await page.locator(".gate-pad h1, #stage h1").first().waitFor();
  if (await page.getByRole("heading", { name: "Put moi on your Home Screen" }).isVisible()) await page.evaluate(`import(document.querySelector("script[type=module]").src).then((m) => { m.ui.setup.step = 2; m.go(location.pathname, { replace: true }); })`);
  await page.getByRole("heading", { name: "Choose a passcode" }).waitFor();
  await types(page);
  await page.getByRole("heading", { name: "Once more" }).waitFor();
  await page.waitForTimeout(400);
  await types(page);
  await page.getByRole("heading", { name: "Add a passkey?" }).waitFor();
  await page.locator(`[data-do="offer:${key ? "yes" : "no"}"]`).click();
  await page.getByRole("heading", { name: "Let it ring" }).waitFor();
  return keys;
}

/** Signed in with the first passcode, and an app given a grant of `level`. */
export async function signedIn(page: Page, context: BrowserContext, s: Server, level = "write") {
  await setUp(page, context, s);
  const app = await new App(s).signUp();
  let redirected = "";
  await page.route("https://claude.example/**", (route) => {
    redirected = route.request().url();
    route.fulfill({ body: "ok" });
  });
  await page.goto(app.authorizeUrl());
  await page.locator(`.level[data-on="${["read", "plan", "write", "exec"].indexOf(level)}"]`).click();
  await page.locator('[data-do="grant:yes"]').click();
  await types(page);
  await page.waitForURL((u) => u.hostname === "claude.example");
  await app.swap(redirected || page.url());
  return app;
}

/** Deny on the approval's page: a phone asks why on a step of its own, a computer beside the question. */
export async function deny(page: Page, reason: string) {
  const step = view(page).locator('[data-do="denying"]');
  await step.or(view(page).locator('[data-do="deny"]')).first().waitFor();
  if (await step.isVisible()) await step.click();
  await view(page).locator("textarea[name=reason]").fill(reason);
  await view(page).locator('[data-do="deny"]').click();
}

/** A plan that waits for the user, applied: the approval's id. */
export async function waiting(app: App, command: string): Promise<string> {
  const plan = (await app.call("moi_plan", { command })).structuredContent.plan;
  const applied = await app.call("moi_apply", { plan: plan.id });
  return applied.structuredContent.waiting;
}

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
