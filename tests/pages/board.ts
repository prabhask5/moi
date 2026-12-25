// The board's own story in a fixture server's moi.db: three grants, the name photos to be removed, a
// write window, a root window, a day's calls. What the pictures of moi's pages show.
// ARCHITECTURE.md § The connector (Testing).
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ROOT, sql, type Server } from "./helpers";

/** The fixture server's fixed clock, in seconds. */
export const NOW = Date.parse(readFileSync(join(ROOT, "tests/fixtures/hosts/atlas/clock"), "utf8").trim()) / 1000;
const HOUR = 3600, DAY = 24 * HOUR;

const q = (v: unknown) => (v === null || v === undefined ? "NULL" : typeof v === "number" ? String(v) : `'${(typeof v === "string" ? v : JSON.stringify(v)).replace(/'/g, "''")}'`);
const put = (s: Server, table: string, row: Record<string, unknown>) => sql(s, `INSERT OR REPLACE INTO ${table} (${Object.keys(row).join(",")}) VALUES (${Object.values(row).map(q).join(",")})`);

export const CHANGES = [
  { what: "Tunnel rule", before: "photos", after: null, undo: "`moi undo 7f3a`" },
  { what: "DNS record", before: "photos.example.com", after: null, undo: "`moi undo 91c2`" },
  { what: "Uptime Kuma", before: "Photos monitor", after: "paused", undo: "`moi undo 0b44`" },
];

/** The grants: Claude writes, a test runner has root on a test server, ChatGPT reads. */
export function grants(s: Server) {
  sql(s, "DELETE FROM mcp_tokens; DELETE FROM mcp_grants");
  put(s, "mcp_clients", { id: "app", name: "Claude", redirect_uris: "[]", made: NOW - 3 * DAY });
  [["claude", "Claude, laptop", "write", "real", 6], ["runner", "Claude, test runner", "exec", "test server 1", 2], ["chatgpt", "ChatGPT, phone", "read", "real", 28]].forEach(([id, name, level, server, days], i) =>
    put(s, "mcp_grants", { id, client: "app", name, level, server, made: NOW - i * HOUR, until: NOW + (days as number) * DAY + 60 }));
}

/** An approval, made two minutes ago: `with` its plan, its answer, its job. */
export function approval(s: Server, id: string, o: { plan?: object; answer?: object; job?: object } = {}) {
  const job = o.job ? `job-${id}` : undefined;
  const plan = { words: ["route", "remove", "photos"], tier: "waits (removal)", why: "removal", window_lets_through: true, changes: CHANGES, effects: [], secrets_asked: [], ...o.plan, ...(job ? { job } : {}) };
  put(s, "mcp_plans", { id: `plan-${id}`, grant_id: "claude", words: plan.words ?? "null", answers: "{}", plan, digest: "", tier: plan.tier, made: NOW - 150, until: NOW + 750 });
  put(s, "mcp_approvals", { id, plan: `plan-${id}`, grant_id: "claude", why: "it removes something", sent: "[]", made: NOW - 120, until: NOW - 120 + HOUR, ...o.answer });
  if (job) put(s, "mcp_jobs", { id: job, grant_id: "claude", kind: "apply", words: (plan.words ?? []).join(" "), state: "done", output: "", changes: CHANGES, started: NOW - 62, ended: NOW - 60, ...o.job });
  return id;
}

/** A write window of 4 hours with its jobs, and a root window with its commands. */
export function windows(s: Server) {
  put(s, "mcp_windows", { id: "w-writes", grant_id: "claude", kind: "writes", opened: NOW - 48 * 60, until: NOW + 3 * HOUR + 12 * 60 });
  const wrote = [["route remove photos", 47, "done", CHANGES], ["monitors sync", 25, "done", [{ what: "Uptime Kuma", before: "up", after: "paused", undo: "`moi undo c2d0`" }]], ["firewall open 8443", 0, "running", []]] as const;
  wrote.forEach(([words, ago, state, changes], i) => put(s, "mcp_jobs", { id: `wrote-${i}`, grant_id: "claude", kind: "apply", words, state, changes, started: NOW - ago * 60, ended: state === "done" ? NOW - ago * 60 + 1 : null, window: "w-writes" }));
}
export function root(s: Server) {
  sql(s, "UPDATE mcp_grants SET level = 'exec' WHERE id = 'claude'");
  put(s, "mcp_windows", { id: "w-root", grant_id: "claude", kind: "root", opened: NOW - 48 * 60, until: NOW + 3 * HOUR + 12 * 60 });
  ["docker compose -f /opt/apps/photos/compose.yml logs --tail 50", "systemctl restart photos", "curl -sI localhost:2342", "journalctl -u moi --since -10m", "du -sh /opt/apps/photos/cache"].forEach((words, i) =>
    put(s, "mcp_jobs", { id: `ran-${i}`, grant_id: "claude", kind: "exec", words, state: i < 4 ? "done" : "running", exit: i < 4 ? 0 : null, started: NOW - (4 - i) * 60, ended: i < 4 ? NOW - (4 - i) * 60 + 1 : null, window: "w-root" }));
}

/** What was called today, oldest last. */
export function calls(s: Server) {
  sql(s, "DELETE FROM mcp_calls");
  const day = [["chatgpt", "moi_read", "audit", "read"], ["claude", "moi_apply", "backup", "applying"], ["claude", "moi_apply", "monitors sync", "applying"], ["runner", "moi_apply", "testbed reset", "applying"], ["runner", "moi_exec", "incus list", "ran on test server 1"], ["chatgpt", "moi_read", "status", "read"], ["claude", "moi_apply", "route add notes", "applying"], ["claude", "approval", "route remove photos", "approved by you"]];
  day.forEach(([grant_id, tool, words, outcome], i) => {
    const at = NOW - (day.length - i) * 11 * 60, job = outcome === "applying" ? `call-${i}` : null;
    put(s, "mcp_calls", { id: i + 1, at, grant_id, tool, words, outcome, job });
    if (job) put(s, "mcp_jobs", { id: job, grant_id, kind: "apply", words, state: "done", changes: words === "route add notes" ? [...CHANGES, CHANGES[0]] : CHANGES.slice(0, 1), started: at, ended: at + 1 });
  });
}

/** The passkeys' devices, named. */
export function devices(s: Server) {
  sql(s, `UPDATE passkeys SET name = 'iPhone', made = ${NOW - DAY}, used = ${NOW - 60}`);
  sql(s, `INSERT OR REPLACE INTO passkeys (id, name, public_key, alg, sign_count, made, used) VALUES ('mac', 'MacBook', x'00', -7, 0, ${NOW - DAY + 60}, ${NOW - 3 * HOUR})`);
}

/** End a window, a minute ago. */
export const close = (s: Server, id: string) => sql(s, `UPDATE mcp_windows SET closed = ${NOW - 60} WHERE id = '${id}'`);
