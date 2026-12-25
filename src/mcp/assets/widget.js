// moi's widget in the chat (MCP Apps): it shows the answer of one of moi's tools, and changes in place
// while an approval waits, until the user answers. Every value is put in with textContent.
// ARCHITECTURE.md § The connector (In the chat).
(() => {
  "use strict";
  const root = document.getElementById("w");
  let asked = 0;
  const pending = new Map();
  let waitingFor = null;

  const post = (message) => window.parent.postMessage(message, "*");
  const request = (method, params) =>
    new Promise((resolve) => {
      asked += 1;
      pending.set(asked, resolve);
      post({ jsonrpc: "2.0", id: asked, method, params });
    });
  const notify = (method, params) => post({ jsonrpc: "2.0", method, params: params || {} });

  // ------------------------------------------------------------------ building blocks
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  };
  const hhmm = (at) => {
    const d = typeof at === "number" ? new Date(at * 1000) : new Date(at);
    return isNaN(d) ? "" : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  };
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many || one + "s"}`;
  const shown = (words) => String(words || "").replace(/^moi /, "");
  const frame = (tag, chip, chipPink) => {
    const w = el("div", "w");
    const top = el("div", "top");
    top.append(el("span", "tag", `moi · ${tag}`));
    if (chip) top.append(el("span", chipPink ? "chip p" : "chip", chip));
    w.append(top);
    return w;
  };
  const rows = (list, mark) => {
    const card = el("div", "card");
    for (const item of list) {
      const row = el("div", "row");
      row.append(mark(item));
      const g = el("div", "g");
      g.append(el("b", "", item.title), el("span", "q sm", item.line));
      row.append(g);
      if (item.code) row.append(el("span", "mono q code", item.code));
      card.append(row);
    }
    return card;
  };
  const circle = (on) => el("i", on ? "st on" : "st");
  const dot = (pink) => el("i", pink ? "dot p" : "dot");
  // as moi's pages word them: the first line of each side; the code that follows `moi undo`
  const side = (v) => (typeof v === "string" ? v.split("\n")[0] : "none");
  const beforeAfter = (c) => `${side(c.before)} → ${side(c.after)}`;
  const undoCode = (c) => {
    const m = /^`?moi undo (\S+)/.exec(c.undo || "");
    return m ? m[1].replace(/`$/, "") : "";
  };
  const stamp = (w, words, blue) => {
    const s = el("span", blue ? "stamp b land" : "stamp land", words);
    w.append(s);
  };
  const by = (sc) => sc.by || {};

  // ------------------------------------------------------------------ views
  function plan(sc) {
    const p = sc.plan || {};
    const left = sc.until && by(sc).at ? Math.max(0, Math.round((sc.until - by(sc).at) / 60)) : null;
    const w = frame("plan", left === null ? "not made yet" : `not made yet · ${left} min`);
    w.append(el("h2", "", shown(`moi ${(p.words || []).join(" ")}`)));
    w.append(el("p", "q", `${by(sc).server || ""}${by(sc).at ? ` · as of ${hhmm(by(sc).at)}` : ""}`));
    const changes = (p.changes || []).map((c) => ({ title: c.what, line: beforeAfter(c) }));
    if (changes.length) w.append(rows(changes, () => circle(false)));
    else w.append(rows([{ title: p.error ? "It ends with an error" : "Nothing changes", line: p.error || "" }], () => circle(false)));
    const foot = p.error
      ? "Nothing would change: the command ends with an error."
      : p.waits
        ? `Waits for you: ${p.waits}.`
        : "Runs at once with this grant.";
    w.append(el("p", "q foot", foot));
    return w;
  }

  function waiting(sc) {
    const sent = (sc.sent || []).length > 0;
    const w = frame("waiting for you", sent ? `sent to your phone ${hhmm(by(sc).at)}` : "on Needs you", true);
    w.append(el("h2", "", shown(sc.command)));
    w.append(el("p", "q", `It waits because ${sc.why || "it needs your yes"}. Approve or deny on your phone, or here:`));
    w.append(el("div", "wline"));
    const open = el("button", "btn s open", "Open the approval page ↗");
    open.addEventListener("click", () => request("ui/open-link", { url: sc.link }));
    w.append(open);
    return w;
  }

  function done(sc) {
    if (sc.kind === "exec") return exec(sc);
    const w = frame("done");
    if (sc.approved) stamp(w, "APPROVED");
    w.append(el("h2", "", shown(sc.command)));
    const changes = (sc.changes || []).map((c) => ({ title: c.what, line: beforeAfter(c), code: undoCode(c) }));
    w.append(rows(changes.length ? changes : [{ title: "Nothing changed", line: "the server was already as asked" }], () => circle(true)));
    const b = by(sc);
    const inside = sc.window ? " · inside your write window" : "";
    w.append(el("p", "q foot", `In moi log as ${b.name} (${b.level}, ${b.server}) · ${sc.seconds || 0} s${inside}`));
    return w;
  }

  function exec(sc) {
    const code = sc.exit === null || sc.exit === undefined ? "–" : sc.exit;
    const w = frame("root", `${by(sc).server} · exit ${code} · ${sc.seconds || 0} s`);
    const term = el("div", "term");
    term.append(el("span", "p", `$ ${sc.command || ""}`));
    term.append(document.createTextNode(sc.output || ""));
    w.append(term);
    return w;
  }

  function denied(sc) {
    const w = frame("denied");
    stamp(w, "DENIED", true);
    w.append(el("h2", "", shown(sc.command)));
    const p = el("p", "q", "Nothing changed.");
    if (sc.reason) {
      p.append(" Your reason: ");
      p.append(el("span", "quote", `“${sc.reason}”`));
    }
    w.append(p);
    return w;
  }

  function expired(sc) {
    const w = frame("not answered");
    w.append(el("h2", "", shown(sc.command)));
    w.append(el("p", "q", "Nobody answered within the hour, so nothing changed."));
    return w;
  }

  function failed(sc) {
    const w = frame(sc.state === "changed" ? "changed" : sc.state || "stopped", null);
    w.append(el("h2", "", shown(sc.command || (sc.plan && `moi ${(sc.plan.words || []).join(" ")}`))));
    if (sc.state === "changed") w.append(el("p", "q", "The server changed since the plan, so nothing was applied. A new plan is on your phone."));
    else w.append(el("p", "q", String(sc.output || "").trim().split("\n").pop() || "It did not finish."));
    const changes = (sc.changes || []).map((c) => ({ title: c.what, line: beforeAfter(c), code: undoCode(c) }));
    if (changes.length) w.append(rows(changes, () => circle(true)));
    return w;
  }

  function status(sc) {
    const a = sc.answer || {};
    const jobs = Array.isArray(a.jobs) ? a.jobs : [];
    const checks = jobs.filter((j) => String(j.name).startsWith("check:"));
    const passing = checks.filter((j) => j.last && j.last.status === "up").length;
    const backup = jobs.find((j) => j.name === "backup");
    const broken = (a.not_working || []).length + (checks.length - passing);
    const waits = sc.waits_for_you || [];
    let title = a.running === false ? "moi's daemon is not running" : broken ? `${plural(broken, "thing")} to look at` : "All well";
    if (waits.length) title += waits.length === 1 ? ", one thing waits" : `, ${waits.length} things wait`;
    const w = frame("status", `${by(sc).server} · read ${hhmm(by(sc).at)}`);
    w.append(el("h2", "", title));
    const list = [];
    if (checks.length) list.push({ title: "Checks", line: `${passing} of ${checks.length} passing`, pink: passing < checks.length });
    if (backup && backup.last) {
      list.push({ title: "Backups", line: backup.last.status === "ok" ? `last ran ${hhmm(backup.last.at)}` : backup.last.message, pink: backup.last.status !== "ok" });
    }
    for (const line of a.not_working || []) list.push({ title: "Not working", line, pink: true });
    if (a.running === false) list.push({ title: "The daemon", line: "not running: `moi doctor --fix` starts it", pink: true });
    for (const line of a.reminders || []) list.push({ title: "Reminder", line, pink: false });
    for (const command of waits) list.push({ title: "Waiting for you", line: command, pink: true });
    if (!list.length) list.push({ title: "Nothing to say", line: "moi has nothing waiting or wrong", pink: false });
    w.append(rows(list, (r) => dot(r.pink)));
    return w;
  }

  function read(sc) {
    if (/^moi status\b/.test(sc.command || "")) return status(sc);
    const w = frame("read", `${by(sc).server} · read ${hhmm(by(sc).at)}`);
    w.append(el("h2", "", shown(sc.command)));
    const box = el("div", "card pad");
    const text = typeof sc.answer === "string" ? sc.answer : JSON.stringify(sc.answer, null, 2);
    box.append(el("div", "json", text));
    w.append(box);
    return w;
  }

  function refused(result) {
    const w = frame("refused");
    const words = ((result.content || [])[0] || {}).text || "";
    w.append(el("p", "q", words.split("\n\n")[0]));
    return w;
  }

  function view(result) {
    const sc = result.structuredContent || {};
    if (sc.ok === false && !sc.state) return refused(result);
    if (sc.plan && !sc.state) return plan(sc);
    if (typeof sc.waiting === "string") return waiting(sc);
    if (sc.state === "waiting") return null;
    if (sc.state === "done") return done(sc);
    if (sc.state === "denied") return denied(sc);
    if (sc.state === "expired") return expired(sc);
    if (sc.state) return failed(sc);
    if ("answer" in sc) return read(sc);
    return refused(result);
  }

  // ------------------------------------------------------------------ showing and waiting
  function show(result, changing) {
    const next = view(result);
    if (!next) return;
    if (changing) next.classList.add("changing");
    next.classList.add("arrive");
    root.replaceChildren(next);
    size();
    const sc = result.structuredContent || {};
    if (typeof sc.waiting === "string" && sc.waiting !== waitingFor) {
      waitingFor = sc.waiting;
      follow(sc);
    }
  }

  // while an approval waits, ask moi_wait again and again; when the user answers, change in place
  async function follow(sc) {
    const id = sc.waiting;
    for (;;) {
      if (waitingFor !== id) return;
      const answer = await request("tools/call", { name: "moi_wait", arguments: { id, seconds: 50 } });
      if (!answer || answer.error) {
        await new Promise((r) => setTimeout(r, 5000));
        continue;
      }
      const state = (answer.structuredContent || {}).state;
      if (state === "waiting") continue;
      if (state) {
        waitingFor = null;
        const next = answer.structuredContent;
        next.by = next.by || sc.by;
        next.command = next.command || sc.command;
        show(answer, true);
        return;
      }
      await new Promise((r) => setTimeout(r, 5000));
    }
  }

  let lastHeight = 0;
  function size() {
    const height = Math.ceil(document.documentElement.getBoundingClientRect().height);
    if (height !== lastHeight) {
      lastHeight = height;
      notify("ui/notifications/size-changed", { width: Math.ceil(document.documentElement.scrollWidth), height });
    }
  }
  new ResizeObserver(size).observe(document.documentElement);

  function theme(context) {
    const t = context && context.theme;
    document.documentElement.classList.toggle("dark", t === "dark");
    document.documentElement.classList.toggle("light", t === "light");
  }

  window.addEventListener("message", (event) => {
    if (event.source !== window.parent) return;
    const m = event.data;
    if (!m || m.jsonrpc !== "2.0") return;
    if (m.id !== undefined && pending.has(m.id) && !m.method) {
      const resolve = pending.get(m.id);
      pending.delete(m.id);
      resolve(m.error ? { error: m.error } : m.result);
      return;
    }
    if (m.method === "ui/notifications/tool-result") show(m.params || {}, false);
    else if (m.method === "ui/notifications/host-context-changed") theme(m.params);
    else if (m.method === "ui/resource-teardown") {
      waitingFor = null;
      if (m.id !== undefined) post({ jsonrpc: "2.0", id: m.id, result: {} });
    }
  });

  request("ui/initialize", {
    protocolVersion: "2026-01-26",
    appInfo: { name: "moi", version: "2" },
    appCapabilities: {},
  }).then((answer) => {
    theme((answer && answer.hostContext) || {});
    notify("ui/notifications/initialized");
  });
})();
