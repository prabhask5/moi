// moi's list in the chat (MCP Apps): every call of moi's tools with what went in and what came out, what
// waits for the user, what was changed. It opens empty, asks moi_board_feed for what is new for as long as
// something happens, and changes in place. Every value is put in with textContent.
// ARCHITECTURE.md § The connector (In the chat).
(() => {
  "use strict";
  const root = document.getElementById("w"), P = window.moiPrints;
  const pictures = P.load(Promise.resolve(Uint8Array.from(atob(PRINTS), (c) => c.charCodeAt(0))));

  // ------------------------------------------------------------------ the chat it is in
  let asked = 0;
  const pending = new Map();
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
  const svg = (tag, set) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(set)) node.setAttribute(k, v);
    return node;
  };
  const button = (cls, text, then) => {
    const node = el("button", cls, text);
    node.type = "button";
    node.addEventListener("click", then);
    return node;
  };
  const time = (at) => (typeof at === "number" ? at * 1000 : Date.parse(at));
  const hhmm = (at) => {
    const d = new Date(time(at));
    return isNaN(d) ? "" : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  };
  const plural = (n, one) => `${n} ${n === 1 ? one : `${one}s`}`;
  const took = (ms) => (ms === undefined || ms < 1000 ? "" : ms < 60000 ? `${Math.round(ms / 1000)} s` : `${Math.round(ms / 60000)} min`);

  // each object means one thing, as in moi's app; what is only looked at is the loupe
  const OBJECT = { route: "tag", certificate: "tag", monitors: "bell", data: "safe", archive: "safe", log: "safe", diff: "safe", backup: "safe", undo: "safe", keep: "safe", firewall: "bricks", exposure: "bricks", updates: "box", boot: "box", apps: "box", secret: "envelope", ssh: "door", cloudflare: "tunnel", mcp: "ticket", app: "phone", adguard: "sign", status: "computer", screen: "computer", doctor: "computer", metrics: "computer", devbox: "computer", config: "computer" };
  const INKS = ["a", "e", "c", "b", "d", "h", "f"], PLANNED = ["pa", "pb", "pc"];
  const ofChange = (what) => (PICTURES.changes.find(([words]) => words.some((w) => String(what).toLowerCase().includes(w))) || [0, ""])[1];
  const pictureOf = (e) => (e.tool === "moi_exec" ? "match" : (e.changes && ofChange(e.changes[0].what)) || OBJECT[String(e.line).split(" ")[0]] || "loupe");

  // ------------------------------------------------------------------ how a call stands, in a word
  const PROBLEM = { access: "Not allowed", not_offered: "Not offered", usage: "Not valid", missing: "Not found", failed: "Failed" };
  const failed = (e) => e.state === "failed" || (e.exit !== undefined && e.exit !== null && e.exit !== 0);
  const word = (e) => {
    if (e.state === "running") return "Running";
    if (e.state === "waiting") return "Waits for you";
    if (e.state === "denied") return "Denied";
    if (e.state === "expired") return "Ran out";
    if (e.state === "failed") return PROBLEM[e.problem] || "Failed";
    if (failed(e)) return `Exit ${e.exit}`;
    if (e.tool === "moi_plan" && !e.read) return "Planned";
    return e.approved ? "Approved" : "Done";
  };
  const tone = (e) => (failed(e) ? "bad" : e.state === "running" ? "run" : e.state === "waiting" ? "wait" : e.state === "denied" || e.state === "expired" ? "not" : "ok");

  // ------------------------------------------------------------------ the list's own parts
  const calls = new Map(); // by entry id: { e, row, … }
  let which = "all", follow = true, slot = 0, app = "";
  const strip = [["loupe", "a"], ["computer", "e"], ["tag", "c"], ["safe", "b"]].map(([n, v]) => {
    const cv = el("canvas", "pr");
    Object.assign(cv.dataset, { n, v });
    cv.addEventListener("click", () => P.touch(cv));
    return cv;
  });
  const title = el("h2", "", "What moi was asked"), chip = el("span", "chip", "opening");
  const dots = svg("svg", { class: "calls", "aria-hidden": "true" });
  const needs = el("div", "needs"), pick = el("div", "pick"), list = el("div", "list"), none = el("p", "none"), found = el("p", "q sm");
  const search = Object.assign(el("input", "find"), { type: "search", placeholder: "Search the calls", autocomplete: "off" });
  search.setAttribute("aria-label", "Search the calls");
  const again = button("btn s", "Play again", () => (playing ? skip() : play()));
  const kinds = [["all", "All"], ["ok", "Done"], ["bad", "Failed"]].map(([key, says]) => {
    const b = button("", says, () => { which = key; sift(); list.scrollTop = 0; });
    b.value = key;
    return b;
  });
  const wg = el("div", "wg board");

  function build() {
    const series = el("div", "series"), body = el("div", "wb"), top = el("div", "wt"), tools = el("div", "tools"), end = el("div", "end");
    series.setAttribute("aria-hidden", "true");
    series.append(...strip);
    top.append(title, chip);
    pick.setAttribute("role", "group");
    pick.setAttribute("aria-label", "Which calls");
    pick.append(...kinds);
    tools.append(pick, search);
    list.tabIndex = 0;
    list.setAttribute("role", "region");
    list.setAttribute("aria-label", "The calls");
    list.append(none);
    found.setAttribute("aria-live", "polite");
    end.append(found, again);
    body.append(top, dots, needs, tools, list, end);
    wg.append(series, body);
    root.replaceChildren(wg);
    for (const e of ["wheel", "touchstart", "pointerdown"]) list.addEventListener(e, () => (follow = false), { passive: true });
    list.addEventListener("scroll", () => { if (list.scrollHeight - list.scrollTop - list.clientHeight < 8) follow = true; }, { passive: true });
    search.addEventListener("input", sift);
    sift();
    pictures.then(() => strip.forEach((cv, i) => P.develop(cv, i * 90)));
  }

  // ------------------------------------------------------------------ one call
  const block = (name, node) => {
    const box = el("div");
    box.append(el("p", "", name), node);
    return box;
  };
  const sides = (c) => `${c.before || "none"} → ${c.after || "none"}`;
  const undo = (c) => (/^`?moi undo (\S+?)`?(?:\s|$)/.exec(c.undo || "") || [])[1] || "";
  function inside(e) {
    const io = el("div", "io");
    const given = e.asked ? `\n${JSON.stringify(e.asked, null, 2)}` : "";
    const line = e.tool === "moi_exec" ? `# ${e.line}` : `moi ${e.line}`.trim();
    io.append(block("Input", el("div", "term pad", `${e.tool}  ${line}${given}`)));
    if (e.state === "waiting" || e.why || e.waits) {
      const why = e.why || e.waits;
      io.append(el("p", "say", e.state === "waiting" ? `It waits for you, because ${why}.` : e.tool === "moi_plan" ? `It would wait for you, because ${why}.` : `It waited for you, because ${why}.`));
    }
    if (e.reason) io.append(el("p", "quote", e.reason));
    if (e.changes) {
      const box = el("div", "made");
      for (const c of e.changes) {
        const row = el("div");
        row.append(el("b", "", c.what), el("span", "", sides(c)));
        if (undo(c)) row.append(el("code", "", `moi undo ${undo(c)}`));
        box.append(row);
      }
      const name = e.tool === "moi_plan" ? "Would change" : e.state === "waiting" || e.state === "denied" || e.state === "expired" ? "Asked for" : "Changed";
      io.append(block(name, box));
    }
    if (e.asks) io.append(block("Asks", el("div", "term pad", e.asks.join("\n"))));
    if (e.state !== "running" && e.state !== "waiting") io.append(block("Output", el("div", "term pad", e.output || e.says || "Nothing.")));
    io.append(el("p", "q sm", [hhmm(e.at), took(e.ms), e.window ? "inside your window" : ""].filter(Boolean).join(" · ")));
    return io;
  }

  function make(e) {
    const row = el("div", "call"), top = button("", null, () => {
      follow = false;
      const on = row.classList.toggle("open");
      top.setAttribute("aria-expanded", String(on));
      if (c.e.state !== "running") P.puff(cv, 0, [0, 0.5]);
    });
    const cv = el("canvas", "pr s"), g = el("span", "g"), says = el("span", "says"), how = el("span", "how"), fold = el("div", "fold"), inner = el("div");
    top.setAttribute("aria-expanded", "false");
    cv.setAttribute("aria-hidden", "true");
    Object.assign(cv.dataset, { n: pictureOf(e), v: "ghost" });
    g.append(el("b", "", e.line || (e.tool === "moi_commands" ? "every command" : e.tool)), says);
    top.append(cv, g, how);
    fold.append(inner);
    row.append(top, fold);
    const c = { e, row, top, cv, says, how, inner, i: calls.size, mark: svg("circle", { r: 0.9 }) };
    calls.set(e.id, c);
    list.append(row);
    return c;
  }

  const inkOf = (c) => (c.e.tool === "moi_plan" && word(c.e) === "Planned" ? PLANNED[c.i % 3] : INKS[c.i % 7]);
  /** A call as it stands: its word, its line, its print and its dot. */
  function put(c, moving) {
    const e = c.e, how = tone(e);
    c.how.className = `how ${how}${moving && how !== "run" ? " set" : ""}`;
    c.how.textContent = word(e);
    c.says.textContent = e.state === "running" ? "" : e.says || "";
    c.inner.replaceChildren(inside(e));
    const mark = failed(e) ? svg("path", {}) : svg("circle", { r: how === "run" ? 3.4 : 3.6, class: how === "run" || how === "wait" ? "lit" : how === "not" ? "not" : "" });
    c.mark.replaceWith(mark);
    c.mark = mark;
    spot(c);
    if (how === "run") {
      P.turnInto(c.cv, { v: "ghost", thin: null });
      if (moving) P.wait(c.cv);
    } else {
      P.turnInto(c.cv, how === "bad" || how === "not" ? { n: pictureOf(e), v: "ghost", thin: 35 } : { n: pictureOf(e), v: inkOf(c), thin: null });
      if (moving) pictures.then(() => P.develop(c.cv));
      else pictures.then(() => P.settle(c.top));
    }
  }

  const COLS = 35;
  function spot(c) {
    const x = (c.i % COLS) * 9 + 4.5, y = ((c.i / COLS) | 0) * 10 + 4.5;
    if (c.mark.nodeName === "path") c.mark.setAttribute("d", `M${x - 2.6} ${y - 2.6}l5.2 5.2M${x + 2.6} ${y - 2.6}l-5.2 5.2`);
    else for (const [k, v] of [["cx", x], ["cy", y]]) c.mark.setAttribute(k, v);
  }

  // the four large prints: each new kind of call turns the next one into its object
  function large(c) {
    const n = pictureOf(c.e), same = strip.find((s) => s.dataset.n === n);
    if (same) {
      if (failed(c.e)) P.no(same, () => P.settle(same.parentElement));
      return;
    }
    const cv = strip[slot++ % strip.length], was = P.rests(cv);
    P.turnInto(cv, { n, v: INKS[(slot * 2 + 1) % 7], thin: null });
    P.morph(cv, was);
  }

  // ------------------------------------------------------------------ the whole list
  const shows = (c) => {
    const e = c.e, q = search.value.trim().toLowerCase();
    if (which === "bad" && !failed(e)) return false;
    if (which === "ok" && (failed(e) || e.state !== "done")) return false;
    return !q || [e.tool, e.line, e.says, e.output, word(e), JSON.stringify(e.changes || "")].join(" ").toLowerCase().includes(q);
  };
  function sift() {
    const all = [...calls.values()], bad = all.filter((c) => failed(c.e)).length, runs = all.filter((c) => c.e.state === "running").length;
    let n = 0;
    for (const c of all) {
      const on = shows(c);
      c.row.classList.toggle("out", !on);
      if (on) n += 1;
    }
    const ok = all.filter((c) => c.e.state === "done" && !failed(c.e)).length;
    [["All", all.length], ["Done", ok], ["Failed", bad]].forEach(([says, many], i) => {
      kinds[i].textContent = `${says} ${many}`;
      kinds[i].setAttribute("aria-pressed", String(kinds[i].value === which));
    });
    none.hidden = n > 0;
    none.textContent = all.length ? "No call says that." : "Nothing yet. What moi is asked comes in here.";
    chip.textContent = moved ? "goes on below" : !all.length ? "listening" : [plural(all.length, "call"), runs ? `${runs} running` : bad ? `${bad} failed` : ""].filter(Boolean).join(" · ");
    found.textContent = stopped || (n === all.length ? (n ? "Tap a call for what went in and what came out." : "") : plural(n, "call"));
    again.hidden = all.length < 2 && !stopped;
    again.textContent = playing ? "Skip to the end" : stopped && !over ? "Look again" : "Play again";
    dots.setAttribute("viewBox", `0 0 ${COLS * 9} ${Math.max(1, Math.ceil(all.length / COLS)) * 10}`);
    wg.classList.toggle("over", over);
    // one that went on elsewhere asks for nothing any more
    waits(over ? [] : all.filter((c) => c.e.state === "waiting"));
    size();
  }

  /** What waits for the user stands above the list, with the way to answer it. */
  let standing = "";
  function waits(all) {
    const now = all.map((c) => c.e.id).join();
    if (now === standing) return;
    standing = now;
    needs.replaceChildren(...all.map((c) => {
      const e = c.e, box = el("div", "card need new"), g = el("div", "g");
      const left = Math.max(0, Math.round((time(e.until) - Date.now() - ahead) / 60000));
      g.append(el("b", "", e.tool === "moi_exec" ? "A command as root" : e.line), el("span", "q sm", `It waits because ${e.why || "it needs your yes"}. ${left ? `${left} min left. ` : ""}Answer on your phone, or here.`));
      box.append(g, button("btn k s", "Open the approval page", () => request("ui/open-link", { url: e.link })));
      return box;
    }));
  }

  /** What the feed gave: new calls, and calls that stand differently now. */
  function take(entries, first) {
    entries.forEach((e, i) => {
      const had = calls.get(e.id), moving = !P.still.matches && (!first || entries.length - i <= 12);
      if (had) {
        had.e = e;
        put(had, moving);
        return;
      }
      const c = make(e);
      dots.append(c.mark);
      if (moving) c.row.classList.add("new");
      put(c, moving);
      if (moving) pictures.then(() => large(c));
    });
    sift();
    if (follow) list.scrollTop = list.scrollHeight;
  }

  // ------------------------------------------------------------------ played again
  let playing = false, timer = 0;
  function skip() {
    clearTimeout(timer);
    playing = false;
    for (const c of calls.values()) {
      c.row.classList.remove("yet");
      put(c, false);
    }
    strip.forEach((cv, i) => P.puff(cv, i * 110));
    sift();
  }
  function play() {
    if (stopped && !over) return look();
    const all = [...calls.values()];
    playing = follow = true;
    for (const c of all) {
      c.row.classList.remove("open", "new");
      c.row.classList.add("yet");
      c.top.setAttribute("aria-expanded", "false");
      c.mark.setAttribute("class", "yet");
    }
    sift();
    const step = (i) => {
      if (!playing) return;
      if (i >= all.length) return skip();
      all[i].row.classList.remove("yet");
      all[i].row.classList.add("new");
      put(all[i], true);
      large(all[i]);
      list.scrollTop = list.scrollHeight;
      timer = setTimeout(step, i < 5 ? 560 : 210, i + 1);
    };
    step(0);
  }

  // ------------------------------------------------------------------ what is new
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const seen = () => new Promise((resolve) => {
    if (!document.hidden) return resolve();
    const look = () => { if (!document.hidden) { document.removeEventListener("visibilitychange", look); resolve(); } };
    document.addEventListener("visibilitychange", look);
  });
  let ahead = 0; // how far the server's clock is from this one, in milliseconds
  let board = "", rev = 0, looking = false, stopped = "", over = false, moved = false;
  const HOLD = 20, QUIET = 10 * 60 * 1000, LONG = 60 * 60 * 1000;
  async function look() {
    if (looking || !board || over) return;
    looking = true;
    stopped = "";
    let last = Date.now(), wrong = 0, first = !calls.size;
    sift();
    while (looking) {
      await seen();
      const quiet = Date.now() - last;
      const open = [...calls.values()].some((c) => c.e.state === "waiting" || c.e.state === "running");
      if (quiet > LONG) { stopped = "Nothing new for an hour, so moi stopped looking."; break; }
      // a chat that rests is asked for now and then, and holds nothing open on the server
      const rests = quiet > QUIET && !open;
      if (rests) await wait(30000);
      const began = Date.now();
      const answer = await request("tools/call", { name: "moi_board_feed", arguments: { board, after: rev, seconds: rests ? 0 : HOLD } });
      const sc = (answer && answer.structuredContent) || {};
      if (sc.ok !== true) {
        if (sc.problem === "missing") { over = true; stopped = sc.error; break; }
        wrong += 1;
        if (wrong > 5) { stopped = "moi does not answer here."; break; }
        await wait(2000 * wrong);
        continue;
      }
      wrong = 0;
      if (sc.now) ahead = sc.now * 1000 - Date.now();
      rev = Math.max(rev, sc.rev || 0);
      if ((sc.entries || []).length) {
        last = Date.now();
        if (playing) skip();
        take(sc.entries, first);
      } else if (Date.now() - began < 1000) await wait(1000);
      first = false;
      // it was shown again further down, where everything goes on
      if (sc.over) { over = moved = true; stopped = "This list goes on further down, with everything in it."; break; }
    }
    looking = false;
    sift();
  }

  // back in view, one that gave up looks again by itself
  document.addEventListener("visibilitychange", () => { if (!document.hidden && stopped && !over) look(); });

  function open(result) {
    const sc = result.structuredContent || {};
    const by = sc.by || {};
    app = by.app || app;
    if (app) title.textContent = `What ${app} asked`;
    if (typeof sc.board === "string" && sc.board !== board) {
      looking = false;
      over = moved = false;
      rev = 0;
      board = sc.board;
      for (const c of calls.values()) { c.row.remove(); c.mark.remove(); }
      calls.clear();
      look();
    } else if (!board) {
      stopped = sc.error || "moi's list did not open.";
      over = true;
      sift();
    }
  }

  // ------------------------------------------------------------------ size, light and dark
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
    if (t) {
      document.documentElement.classList.toggle("dark", t === "dark");
      document.documentElement.classList.toggle("light", t === "light");
    }
    pictures.then(() => P.settle(root));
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
    if (m.method === "ui/notifications/tool-result") open(m.params || {});
    else if (m.method === "ui/notifications/host-context-changed") theme(m.params);
    else if (m.method === "ui/resource-teardown") {
      looking = false;
      over = true;
      if (m.id !== undefined) post({ jsonrpc: "2.0", id: m.id, result: {} });
    }
  });

  build();
  request("ui/initialize", {
    protocolVersion: "2026-01-26",
    appInfo: { name: "moi", version: "3" },
    appCapabilities: {},
  }).then((answer) => {
    theme((answer && answer.hostContext) || {});
    notify("ui/notifications/initialized");
  });
})();
