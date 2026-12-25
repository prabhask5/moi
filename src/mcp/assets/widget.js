// moi's widget in the chat (MCP Apps): it shows the answer of one of moi's tools, and changes in place
// while an approval waits, until the user answers. Every value is put in with textContent.
// ARCHITECTURE.md § The connector (In the chat).
(() => {
  "use strict";
  const root = document.getElementById("w"), P = window.moiPrints;
  let asked = 0;
  const pending = new Map();
  let waitingFor = null;
  const pictures = P.load(Promise.resolve(Uint8Array.from(atob(PRINTS), (c) => c.charCodeAt(0))));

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
  const plural = (n, one) => `${n} ${n === 1 ? one : `${one}s`}`;
  const shown = (words) => String(words || "").replace(/^moi /, "");
  const by = (sc) => sc.by || {};

  // the prints: as moi's pages choose them, one for each change
  const ofChange = (what) => (PICTURES.changes.find(([words]) => words.some((w) => String(what).toLowerCase().includes(w))) || [0, "computer"])[1];
  const ofCommand = (line) => (PICTURES.commands.find(([words]) => words.includes(shown(line).split(/\s/)[0])) || [0, "computer"])[1];
  const PLANNED = ["pa", "pb", "pc"], MADE = ["a", "e", "c", "b", "d", "h", "f"], NOT = ["ghost"];
  const counted = (sc, inks, thin) => {
    const changes = sc.changes?.length ? sc.changes : sc.wanted?.length ? sc.wanted : sc.plan?.changes || [];
    const names = sc.kind === "exec" ? ["match"] : changes.length ? changes.slice(0, 8).map((c) => ofChange(c.what)) : [ofCommand(sc.command || (sc.plan?.words || []).join(" "))];
    return names.map((n, i) => [n, sc.kind === "exec" && inks === MADE ? "g" : inks[i % inks.length], thin]);
  };
  const chip = (text, waits) => el("span", waits ? "chip w" : "chip", text);
  const stamp = (word, blue) => el("span", blue ? "stamp b" : "stamp", word);
  /** A card: its prints, its title with what stands beside it, then the rest. */
  const card = (prints, title, beside, ...rest) => {
    const w = el("div", "wg"), series = el("div", "series"), body = el("div", "wb"), top = el("div", "wt");
    series.setAttribute("aria-hidden", "true");
    for (const [n, v, thin] of prints) {
      const cv = el("canvas", "pr");
      Object.assign(cv.dataset, { n, v, ...(thin ? { thin } : {}) });
      series.append(cv);
    }
    top.append(el("h2", "", title), ...(beside ? [beside] : []));
    body.append(top, ...rest);
    w.append(series, body);
    return w;
  };
  const rows = (list, two) => {
    const box = el("div", two ? "two" : "blocks");
    for (const item of list) {
      const row = el("div", "card row"), g = el("div", "g");
      row.append(el("i", item.on ? "st on" : "st"));
      g.append(el("b", "", item.title), el("span", "q sm", item.line));
      row.append(g);
      if (item.code) row.append(el("span", "mono q", item.code));
      box.append(row);
    }
    return box;
  };
  const foot = (text) => el("p", "q sm after", text);
  /** Time left as a line of dots, as the pages have it. */
  const drain = (left, says, then) => {
    const box = el("div", "drain"), ft = el("div", "ft"), svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    ft.append(el("span", "", says), el("span", "", then));
    svg.setAttribute("viewBox", "0 0 576 9");
    svg.setAttribute("aria-hidden", "true");
    for (let i = 0; i < 64; i++) {
      const c = document.createElementNS("http://www.w3.org/2000/svg", "circle"), of = Math.max(0, Math.min(1, left * 64 - i));
      for (const [k, v] of Object.entries({ cx: i * 9 + 4.5, cy: 4.5, r: (0.9 + 3.1 * of).toFixed(2) })) c.setAttribute(k, v);
      if (of > 0 && left * 64 - i <= 1) c.setAttribute("class", "lit");
      svg.append(c);
    }
    box.append(ft, svg);
    return box;
  };
  // as moi's pages word them: the first line of each side; the code that follows `moi undo`
  const side = (v) => (typeof v === "string" ? v.split("\n")[0] : "none");
  const beforeAfter = (c) => `${side(c.before)} → ${side(c.after)}`;
  const undoCode = (c) => {
    const m = /^`?moi undo (\S+)/.exec(c.undo || "");
    return m ? m[1].replace(/`$/, "") : "";
  };
  const made = (sc) => (sc.changes || []).map((c) => ({ title: c.what, line: beforeAfter(c), code: undoCode(c), on: true }));

  // ------------------------------------------------------------------ views
  function plan(sc) {
    const p = sc.plan || {};
    const left = sc.until && by(sc).at ? Math.max(0, Math.round((sc.until - by(sc).at) / 60)) : null;
    const changes = (p.changes || []).map((c) => ({ title: c.what, line: beforeAfter(c) }));
    const nothing = [{ title: p.error ? "It ends with an error" : "Nothing changes", line: p.error || "" }];
    const then = p.error ? "Nothing would change." : p.waits ? `It would wait for you: ${p.waits}.` : "Runs at once with this grant.";
    const on = [by(sc).server && `On ${by(sc).server}`, by(sc).at && `as of ${hhmm(by(sc).at)}`].filter(Boolean).join(", ");
    return card(counted(sc, PLANNED), shown((p.words || []).join(" ")), chip(left === null ? "not made yet" : `not made yet · ${left} min`), rows(changes.length ? changes : nothing), foot(`${on}${on ? ". " : ""}${then}`));
  }

  function waiting(sc) {
    const at = by(sc).at, left = sc.until && at ? sc.until - at : 3600;
    const sent = (sc.sent || []).length ? `sent ${hhmm(at)}` : "on Needs you";
    const open = el("button", "btn k s", "Open the approval page");
    open.addEventListener("click", () => request("ui/open-link", { url: sc.link }));
    return card(counted(sc, PLANNED), sc.kind === "exec" ? "a command as root" : shown(sc.command), chip("waits for you", true), el("p", "q", `It waits because ${sc.why || "it needs your yes"}. Answer on your phone, or here.`), drain(Math.min(1, left / 3600), `${Math.round(left / 60)} min left`, sent), open);
  }

  function done(sc) {
    if (sc.kind === "exec") return exec(sc);
    const list = made(sc), b = by(sc);
    const inside = sc.window ? " · inside your write window" : "";
    return card(counted(sc, MADE), shown(sc.command), sc.approved ? stamp("APPROVED") : chip("done"), rows(list.length ? list : [{ title: "Nothing changed", line: "the server was already as asked", on: true }]), foot(`In moi log as ${b.name} · ${b.level} on ${b.server} · ${sc.seconds || 0} s${inside}`));
  }

  function exec(sc) {
    const code = sc.exit === null || sc.exit === undefined ? "–" : sc.exit;
    const term = el("div", "term pad");
    term.append(el("b", "", `$ ${sc.command || ""}`), document.createTextNode(sc.output || ""));
    return card([["match", "g"]], `root, on ${by(sc).server}`, chip(`exit ${code} · ${sc.seconds || 0} s`), term);
  }

  function denied(sc) {
    const p = el("p", "q", sc.reason ? "Nothing changed. You said:" : "Nothing changed.");
    return card(counted(sc, NOT, 35), shown(sc.command), stamp("DENIED", true), p, ...(sc.reason ? [el("p", "quote", sc.reason)] : []));
  }

  function expired(sc) {
    return card(counted(sc, NOT, 50), shown(sc.command), chip("ran out"), el("p", "q", "Nobody answered within the hour, so nothing changed."));
  }

  function failed(sc) {
    const changed = sc.state === "changed", list = made(sc);
    const words = changed ? "The server changed since the plan, so nothing was applied. A new plan is on your phone." : String(sc.output || "").trim().split("\n").pop() || "It did not finish.";
    return card(changed || !list.length ? counted(sc, NOT, 35) : counted(sc, MADE), shown(sc.command || (sc.plan?.words || []).join(" ")), chip(changed ? "changed" : sc.state), el("p", "q", words), ...(list.length ? [el("div", "after"), rows(list)] : []));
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
    const list = [], prints = [];
    const add = (picture, inks, title, line, on) => { list.push({ title, line, on }); prints.push([picture, inks]); };
    if (checks.length) add("loupe", passing < checks.length ? "g" : "h", "Checks", `${passing} of ${checks.length} passing`, passing === checks.length);
    if (backup && backup.last) add("safe", "c", "Backups", backup.last.status === "ok" ? `last ran ${hhmm(backup.last.at)}` : backup.last.message, backup.last.status === "ok");
    for (const line of a.not_working || []) add("computer", "g", "Not working", line);
    if (a.running === false) add("computer", "g", "The daemon", "not running: `moi doctor --fix` starts it");
    for (const line of a.reminders || []) add("bulb", "e", "Reminder", line);
    for (const command of waits) add("phone", "b", "Waiting for you", command);
    if (!list.length) add("computer", "d", "Nothing to say", "moi has nothing waiting or wrong", true);
    return card(prints.slice(0, 6), title, chip(`read ${hhmm(by(sc).at)}`), rows(list, true));
  }

  function read(sc) {
    if (/^moi status\b/.test(sc.command || "")) return status(sc);
    const box = el("div", "term pad", typeof sc.answer === "string" ? sc.answer : JSON.stringify(sc.answer, null, 2));
    return card([["loupe", "h"]], shown(sc.command), chip(`read ${hhmm(by(sc).at)}`), box);
  }

  function refused(result) {
    const words = ((result.content || [])[0] || {}).text || "";
    return card([["plug", "ghost"]], "Refused", null, el("p", "q", words.split("\n\n")[0]));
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
  function show(result) {
    const next = view(result);
    if (!next) return;
    const was = P.large(root).map(P.rests);
    next.querySelector(".wb").classList.add("arrive");
    root.replaceChildren(next);
    const prints = P.large(next);
    // while the pictures are unpacked, and when nothing was there: out of the even dots
    if (!was.length) prints.forEach(P.wait);
    pictures.then(() => prints.forEach((cv, i) => {
      const is = P.rests(cv), old = was[i % was.length];
      if (!old) P.develop(cv, i * 90);
      else if (old.n !== is.n) P.morph(cv, old, i * 40);
      else if (is.v === "ghost" && old.v !== "ghost") P.lift(cv, old.v, i * 120);
      else if (old.v !== is.v) { P.turnInto(cv, { v: old.v, thin: null }); P.ink(cv, is.v, i * 160); }
      else P.settle(cv.parentElement);
    }));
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
        show(answer);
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
    pictures.then(() => P.settle(root));
  }

  root.addEventListener("click", (event) => event.target.nodeName === "CANVAS" && P.touch(event.target));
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
    if (m.method === "ui/notifications/tool-result") show(m.params || {});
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
