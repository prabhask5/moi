// moi's list in the chat (MCP Apps): every call of moi's tools with what went in and what came out, what
// waits for the user, what was changed. It opens empty, asks moi_board_feed for what is new for as long as
// something happens, and changes in place. Every value is put in with textContent.
// ARCHITECTURE.md § The connector (In the chat).
(() => {
  "use strict";
  const root = document.getElementById("w"), P = window.moiPrints, S = window.moiScenes;
  const { el, svg, button, plural, took } = S;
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
  const time = (at) => (typeof at === "number" ? at * 1000 : Date.parse(at));
  const hhmm = (at) => {
    const d = new Date(time(at));
    return isNaN(d) ? "" : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  };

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
  const stage = el("div", "stage"), needs = el("div", "needs"), pick = el("div", "pick"), list = el("div", "list"), none = el("p", "none"), found = el("p", "q sm");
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
    const body = el("div", "wb"), top = el("div", "wt"), tools = el("div", "tools"), end = el("div", "end");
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
    stage.setAttribute("aria-live", "off");
    body.append(top, dots, needs, stage, tools, list, end);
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
  const act = {
    size: () => size(),
    hold: (e) => (held = e.id),
    open: (url) => request("ui/open-link", { url }),
    /** The user's no; what went wrong with it, or nothing. */
    deny: async (e, reason) => {
      const answer = await request("tools/call", { name: "moi_board_deny", arguments: { approval: e.approval, reason: reason.trim() } });
      const sc = (answer && answer.structuredContent) || {};
      return sc.ok === true ? "" : sc.error || "It was not denied. Deny it on the approval page.";
    },
  };
  const clock = () => Date.now() + ahead;
  function inside(e) {
    const io = el("div", "io");
    const given = e.asked ? `\n${JSON.stringify(e.asked, null, 2)}` : "";
    const line = e.tool === "moi_exec" ? `# ${e.line}` : `moi ${e.line}`.trim();
    io.append(block("Input", el("div", "term pad", `${e.tool}  ${line}${given}`)));
    // the list's own row asks for nothing: what waits is answered above it
    const shown = S.draw(e, { most: 40, act: null, now: clock });
    if (shown.childNodes.length) io.append(shown);
    const drawn = e.view || e.changes || S.kindOf(e) === "root";
    if (drawn && e.output && S.kindOf(e) !== "root") {
      const whole = el("details");
      whole.append(el("summary", "", "The answer as text"), el("div", "term pad", e.output));
      whole.addEventListener("toggle", () => size());
      io.append(whole);
    }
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

  // ------------------------------------------------------------------ the latest call, large
  const series = el("div", "series");
  /** The prints of a call: one for each change, white until it is made; for all else the four kinds seen last. */
  function prints(e, moving) {
    const kind = S.kindOf(e), all = (e.changes || []).slice(0, 4), own = kind === "root" || all.length;
    const cvs = own ? (kind === "root" && !all.length ? ["match"] : all.map((c) => ofChange(c.what) || pictureOf(e))) : null;
    const key = cvs ? `${e.id}:${cvs.join()}` : "";
    if (!cvs) {
      if (series.dataset.of) series.replaceChildren(...strip);
      series.dataset.of = "";
      return large(e, moving);
    }
    const fresh = series.dataset.of !== key;
    if (fresh) {
      series.dataset.of = key;
      series.replaceChildren(...cvs.map((n) => {
        const cv = el("canvas", "pr");
        Object.assign(cv.dataset, { n, v: "ghost" });
        cv.addEventListener("click", () => P.touch(cv));
        return cv;
      }));
    }
    const made = e.state === "done" && kind !== "plan" ? cvs.length : e.made || 0;
    [...series.children].forEach((cv, i) => {
      const no = e.state === "denied" || e.state === "expired" || (failed(e) && i >= made);
      const v = no ? "ghost" : kind === "plan" ? PLANNED[i % 3] : i < made ? INKS[(Number(e.id) + i * 2) % 7] : "ghost";
      const was = cv.dataset.v, same = !fresh && was === v && !no;
      if (same && e.state !== "waiting") return;
      if (!moving) { P.turnInto(cv, { v, thin: no ? 35 : null }); P.settle(series); return; }
      if (no) { P.turnInto(cv, { v: "ghost", thin: 35 }); P.no(cv, () => P.settle(series)); }
      else if (e.state === "running" && i >= made) P.wait(cv);
      else if (e.state === "waiting") P.ring(cv, i * 120);
      else if (fresh) { P.turnInto(cv, { v, thin: null }); P.develop(cv, i * 160); }
      else P.ink(cv, v, i * 200);
    });
  }
  // the four large prints: each new kind of call turns the next one into its object
  function large(e, moving) {
    const n = pictureOf(e), same = strip.find((s) => s.dataset.n === n);
    if (same) {
      if (moving && failed(e)) P.no(same, () => P.settle(same.parentElement));
      return;
    }
    const cv = strip[slot++ % strip.length], was = P.rests(cv);
    P.turnInto(cv, { n, v: INKS[(slot * 2 + 1) % 7], thin: null });
    if (moving) P.morph(cv, was);
    else P.settle(series);
  }

  // how long a call stands before another takes its place, in milliseconds: the user's answer, longer
  const answered = (e) => e.state === "denied" || e.state === "expired" || (e.state === "done" && !!e.approved);
  const dwell = (e) => (answered(e) ? 2600 : 900);
  let on = null, since = 0, later = 0, ticks = 0, turns = 0;
  let held = 0; // the one the user is answering: nothing takes its place until it is answered
  /** What stands there: the call that moved last. */
  function best() {
    const all = [...calls.values()].filter((c) => !c.row.classList.contains("yet"));
    const mine = all.find((c) => c.e.id === held && c.e.state === "waiting");
    if (!mine) held = 0;
    return (playing ? all.at(-1) : mine || all.reduce((a, c) => (!a || c.turn >= a.turn ? c : a), null))?.e;
  }
  function show(moving) {
    const e = best();
    // a list that went on further down is what it was, and asks for nothing
    stage.hidden = !e || moved;
    if (!e || moved) return;
    const other = !on || on.id !== e.id;
    if (!other && JSON.stringify(on) === JSON.stringify(e)) return;
    const left = on ? since + dwell(on) - Date.now() : 0;
    if (other && on && moving && !playing && !held && left > 0) {
      clearTimeout(later);
      later = setTimeout(show, left, moving);
      return;
    }
    const had = !other && on.changes ? on.made || 0 : 0, was = other ? "" : on.state;
    on = { ...e };
    if (other || was !== e.state) since = Date.now();
    const top = el("div", "sh"), line = el("p", `cmd${other && moving ? " fresh" : ""}`);
    top.append(el("span", "tag", NAMES[S.kindOf(e)]), el("span", `how ${tone(e)}`, e.changes && e.state === "running" ? `${e.made || 0} of ${e.changes.length}` : word(e)));
    line.append(el("span", "typed", `moi ${e.line || "commands"}`));
    line.hidden = S.kindOf(e) === "root"; // its terminal says it
    const scene = S.draw(e, { most: 6, had, act: over ? null : act, now: clock });
    stage.className = `stage${moving ? " moves" : ""}${was && was !== e.state ? " turned" : ""}${other ? " other" : ""}`;
    stage.replaceChildren(top, line, scene);
    prints(e, moving);
    sift();
    clearInterval(ticks);
    const drain = stage.querySelector(".drain");
    if (drain) ticks = setInterval(() => drain.tick(), 1000);
    size();
  }
  const NAMES = { root: "As root", read: "Read", plan: "Plan", change: "Change" };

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
    if (moved) stage.hidden = true;
    // one that went on elsewhere asks for nothing any more
    waits(over ? [] : all.filter((c) => c.e.state === "waiting"));
    size();
  }

  /** What waits for the user stays above everything while another call stands large. */
  let standing = "";
  function waits(all) {
    const rest = all.filter((c) => !on || c.e.id !== on.id), now = rest.map((c) => c.e.id).join();
    if (now === standing) return;
    standing = now;
    needs.replaceChildren(...rest.map((c) => {
      const e = c.e, box = el("div", "card need new"), g = el("div", "g");
      g.append(el("b", "", e.tool === "moi_exec" ? `# ${e.line}` : `moi ${e.line}`), el("span", "q sm", `It waits for you, because ${e.why || "it needs your yes"}.`));
      box.append(g, button("btn k s", "Answer", () => { held = e.id; show(!P.still.matches); }));
      return box;
    }));
  }

  /** What the feed gave: new calls, and calls that stand differently now. */
  function take(entries, first) {
    const theirs = [];
    entries.forEach((e, i) => {
      const had = calls.get(e.id), moving = !P.still.matches && (!first || entries.length - i <= 12);
      if (had) {
        if (answered(e) && !answered(had.e)) theirs.push(had);
        had.e = e;
        had.turn = ++turns;
        put(had, moving);
        return;
      }
      const c = make(e);
      c.turn = ++turns;
      dots.append(c.mark);
      if (moving) c.row.classList.add("new");
      put(c, moving);
    });
    // what the user answered moved last, so that their answer is seen
    for (const c of theirs) c.turn = ++turns;
    pictures.then(() => { show(!P.still.matches && !first); sift(); });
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
    on = null;
    show(false);
    [...series.children].forEach((cv, i) => P.puff(cv, i * 110));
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
      show(true);
      list.scrollTop = list.scrollHeight;
      timer = setTimeout(step, S.kindOf(all[i].e) === "read" ? 700 : 1500, i + 1);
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
      on = null;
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
