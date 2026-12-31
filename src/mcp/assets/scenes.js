// How each kind of call is drawn in moi's list: a plan and its changes, a change that waits, is made, is
// approved or denied, a command as root in a terminal, and what was read as marks, apps, graphs, a diff,
// moments or a table. The list shows the latest one large, and each one again in its opened row.
// Every value is put in with textContent. ARCHITECTURE.md § The connector (In the chat).
window.moiScenes = (() => {
  "use strict";
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  };
  const svg = (tag, set, ...kids) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(set)) node.setAttribute(k, v);
    node.append(...kids);
    return node;
  };
  const button = (cls, text, then) => {
    const node = el("button", cls, text);
    node.type = "button";
    node.addEventListener("click", then);
    return node;
  };
  const plural = (n, one) => `${n} ${n === 1 ? one : `${one}s`}`;
  const took = (ms) => (ms === undefined || ms < 1000 ? "" : ms < 60000 ? `${Math.round(ms / 1000)} s` : `${Math.round(ms / 60000)} min`);
  const clock = (at) => {
    const d = new Date(typeof at === "number" ? at * 1000 : Date.parse(at));
    if (isNaN(d)) return "";
    const day = d.toDateString() === new Date().toDateString() ? "" : `${d.toLocaleDateString([], { month: "short", day: "numeric" })} `;
    return day + d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  };
  /** Each child comes in after the one before it. */
  const inTurn = (box) => {
    [...box.children].forEach((c, i) => c.style.setProperty("--i", Math.min(i, 14)));
    return box;
  };

  // ------------------------------------------------------------------ marks
  const TICK = "M6 12.5l4 4 8-9", CROSS = "M7.5 7.5l9 9M16.5 7.5l-9 9";
  /** A ring: empty, with a tick or with a cross. */
  const ring = (ok) => {
    const s = svg("svg", { class: `ring ${ok === true ? "ok" : ok === false ? "bad" : ""}`, viewBox: "0 0 24 24", "aria-hidden": "true" }, svg("circle", { cx: 12, cy: 12, r: 10 }));
    if (ok === true || ok === false) s.append(svg("path", { d: ok ? TICK : CROSS, pathLength: 1 }));
    return s;
  };
  const more = (n) => el("p", "q sm more", `and ${n} more`);
  /** At most `most` of a view's rows, and how many are left out. */
  const some = (view, most) => {
    const rows = view.rows.slice(0, most);
    return [rows, view.rows.length - rows.length + (view.more || 0)];
  };

  function marks(view, most) {
    const box = el("div"), [rows, left] = some(view, most);
    if (view.head) box.append(apps({ rows: [view.head] }, 1));
    const list = el("div", `marks${view.way ? " way" : ""}`);
    for (const r of rows) {
      const row = el("div", "mark"), g = el("div", "g");
      g.append(el("b", "", r.name));
      if (r.line) g.append(el("span", "", r.line));
      row.append(ring(r.ok), g);
      list.append(row);
    }
    box.append(inTurn(list));
    if (left > 0) box.append(more(left));
    return box;
  }

  // a day in 24 dots: full where it was up all hour, in another ink where it was not, small where nobody looked
  const day = (hours) => {
    const s = svg("svg", { class: "day", viewBox: "0 0 192 8", "aria-hidden": "true" });
    (hours || []).slice(-24).forEach((h, i) => s.append(svg("circle", { cx: i * 8 + 4, cy: 4, r: h === null ? 1 : 3, class: h === null ? "un" : h === 1 ? "" : "lo" })));
    return s;
  };
  const APP = { up: "ok", down: "bad", failed: "bad", stopped: "bad" };
  function apps(view, most) {
    const box = el("div"), [rows, left] = some(view, most), grid = el("div", "apps");
    for (const a of rows) {
      const card = el("div", "app"), top = el("div", "ap");
      top.append(el("b", "", a.name), el("span", `how ${APP[a.state] || "not"}`, a.state || "not known"));
      card.append(top, day(a.day));
      if (a.line) card.append(el("span", "q sm", a.line));
      grid.append(card);
    }
    box.append(inTurn(grid));
    if (left > 0) box.append(more(left));
    return box;
  }

  function graphs(view, most) {
    const grid = el("div", "graphs");
    for (const g of view.rows.slice(0, most)) {
      const box = el("div", "graph"), top = el("div", "ap"), known = g.values.filter((v) => v !== null);
      const high = Math.max(...known, 0), full = g.unit === "%" ? 100 : Math.max(g.max || 0, high, 1);
      top.append(el("b", "", g.name), el("span", "now", g.now === null ? "" : `${g.now} ${g.unit}`));
      const n = g.values.length || 1, s = svg("svg", { viewBox: `0 0 ${n * 5} 46`, preserveAspectRatio: "none", role: "img", "aria-label": `${g.name}, the last 24 hours: at most ${high} ${g.unit}` });
      // columns of dots, as the prints are made of
      g.values.forEach((v, i) => {
        if (v === null) return;
        const h = Math.max(2, (v / full) * 44);
        s.append(svg("rect", { x: i * 5 + 0.8, y: 46 - h, width: 3.4, height: h, rx: 1.2, class: v === high && high > 0 ? "hi" : "" }));
      });
      box.append(top, s, el("span", "q sm", known.length ? `24 hours · at most ${high} ${g.unit}` : "no readings"));
      grid.append(box);
    }
    return inTurn(grid);
  }

  const STATUS = { A: "new", M: "changed", D: "gone", R: "renamed" };
  function diff(view, most) {
    const box = el("div", "diff");
    let left = most * 3;
    for (const f of view.files) {
      if (left <= 0) break;
      const file = el("div", "file"), top = el("p", "ap");
      top.append(el("b", "", f.path), el("span", "q sm", STATUS[f.status] || ""));
      const lines = el("div", "lines");
      for (const l of f.lines.slice(0, left)) lines.append(el("span", l.startsWith("@@") ? "at" : l[0] === "+" ? "add" : l[0] === "-" ? "del" : "", l || " "));
      left -= f.lines.length + 1;
      file.append(top, inTurn(lines));
      box.append(file);
    }
    const out = view.files.length - box.children.length + (view.more || 0);
    if (out > 0) box.append(more(out));
    return box;
  }

  function moments(view, most) {
    const box = el("div"), [rows, left] = some(view, most), list = el("div", "moments");
    for (const m of rows) {
      const row = el("div", "moment"), g = el("div", "g");
      g.append(el("b", "", m.name || "a change"));
      if (m.line) g.append(el("span", "", m.line));
      row.append(el("time", "", clock(m.at)), el("i", m.ok === false ? "bad" : ""), g);
      list.append(row);
    }
    box.append(inTurn(list));
    if (left > 0) box.append(more(left));
    return box;
  }

  function table(view, most) {
    const box = el("div"), [rows, left] = some(view, most), wide = el("div", "wide"), t = el("table"), head = el("tr"), body = el("tbody"), top = el("thead");
    head.append(...view.columns.map((c) => el("th", "", c)));
    top.append(head);
    body.append(...rows.map((r) => {
      const tr = el("tr");
      tr.append(...r.map((v) => el("td", "", v)));
      return tr;
    }));
    t.append(top, inTurn(body));
    wide.append(t);
    box.append(wide);
    if (left > 0) box.append(more(left));
    return box;
  }

  function values(view, most) {
    const list = el("dl", "values");
    for (const [name, value] of view.rows.slice(0, most)) {
      const row = el("div");
      row.append(el("dt", "", name), el("dd", "", value));
      list.append(row);
    }
    return inTurn(list);
  }

  const VIEWS = { marks, apps, graphs, diff, moments, table, values };

  // ------------------------------------------------------------------ a change
  const undoOf = (c) => (/^`?(moi [^`]+)`?/.exec(c.undo || "") || [])[1] || "";
  const sides = (c) => {
    const line = el("span");
    if (c.before) line.append(el("s", "", c.before));
    if (c.before && c.after) line.append(" → ");
    if (c.after) line.append(el("em", "", c.after));
    if (!c.before && !c.after) line.textContent = "";
    return line;
  };
  /** The changes, each with its ring: empty while only wanted, ticked once made. */
  function changes(e, most) {
    const made = e.state === "done" && e.tool !== "moi_plan" ? e.changes.length : e.tool === "moi_plan" ? 0 : e.made || 0;
    const box = el("div", "marks made"), all = e.changes.slice(0, most);
    all.forEach((c, i) => {
      const is = i < made, row = el("div", "mark"), g = el("div", "g");
      g.append(el("b", "", c.what), sides(c));
      if (is && undoOf(c)) g.append(el("code", "", undoOf(c)));
      const now = e.state === "running" && i === made;
      const r = ring(is ? true : e.state === "failed" && i === made ? false : null);
      if (now) r.classList.add("now");
      row.append(r, g);
      row.style.setProperty("--i", Math.min(i, 8));
      box.append(row);
    });
    const out = el("div", "changes");
    out.append(box);
    if (e.changes.length > most) out.append(more(e.changes.length - most));
    return out;
  }

  /** The time left, as a line of dots that go out one by one. */
  const DOTS = 32;
  function drain(e, now) {
    const box = el("div", "drain"), top = el("div", "ft"), says = el("span"), s = svg("svg", { viewBox: `0 0 ${DOTS * 10} 10`, "aria-hidden": "true" });
    const dots = Array.from({ length: DOTS }, (_, i) => svg("circle", { cx: i * 10 + 5, cy: 5, r: 3.4 }));
    top.append(says, el("span", "", "then nothing changes"));
    s.append(...dots);
    box.append(top, s);
    box.tick = () => {
      const left = Math.max(0, e.until * 1000 - now()), full = Math.max(1, (e.until - e.at) * 1000), on = Math.ceil((left / full) * DOTS);
      says.textContent = left > 90000 ? `${Math.round(left / 60000)} min left` : `${Math.ceil(left / 1000)} s left`;
      dots.forEach((d, i) => d.setAttribute("class", i < on - 1 ? "" : i === on - 1 ? "lit" : "out"));
    };
    box.tick();
    return box;
  }

  /** Yes on moi's own page, where the passkey is; no right here, with a reason if there is one. */
  function answer(e, act) {
    const box = el("div", "answer");
    const ask = () => {
      const row = [button("btn k", "Open the approval page", () => act.open(e.link))];
      if (e.approval) row.push(button("btn", "Deny", why));
      box.replaceChildren(...row);
      act.size();
    };
    const why = () => {
      act.hold(e);
      const field = Object.assign(el("input", "find"), { type: "text", maxLength: 400, placeholder: "Why? It is told, if you say", autocomplete: "off" });
      field.setAttribute("aria-label", "Why you deny it");
      const wrong = el("p", "said-error"), no = button("btn k", "Deny it", async () => {
        no.disabled = back.disabled = true;
        no.textContent = "Denying";
        const problem = await act.deny(e, field.value);
        if (!problem) return;
        no.disabled = back.disabled = false;
        no.textContent = "Deny it";
        wrong.textContent = problem;
        act.size();
      }), back = button("btn", "Back", ask);
      field.addEventListener("keydown", (k) => { if (k.key === "Enter") no.click(); });
      box.replaceChildren(field, no, back, wrong);
      field.focus({ preventScroll: true });
      act.size();
    };
    ask();
    return box;
  }

  // ------------------------------------------------------------------ as root
  function terminal(e, most) {
    const box = el("div", `tty${e.state === "running" ? " on" : ""}`), bar = el("div", "bar"), body = el("div", "out");
    bar.append(el("b", "", "root"), el("span", "", e.window ? "inside your window" : e.approved && e.state === "running" ? "approved by you" : e.state === "waiting" ? "not run yet" : ""));
    const line = el("p", "cmd");
    line.append(el("i", "", "# "), el("span", "typed", e.line));
    body.append(line);
    if (e.state === "running" || e.state === "waiting") body.append(el("p", "cur"));
    else if (e.state !== "denied" && e.state !== "expired") {
      const said = String(e.output || "").replace(/\n+$/, "").split("\n"), shown = said.slice(0, most * 3);
      const lines = el("div", "lines");
      lines.append(...shown.map((l) => el("span", "", l || " ")));
      body.append(inTurn(lines));
      if (said.length > shown.length) body.append(el("p", "rest", `and ${plural(said.length - shown.length, "line")} more`));
    }
    box.append(bar, body);
    const ended = e.exit !== undefined && e.exit !== null, mark = stamp(e);
    if (ended || mark) {
      const foot = el("div", "foot");
      if (ended) foot.append(ring(e.exit === 0), el("b", "", `exit ${e.exit}`), el("span", "", took(e.ms)));
      else foot.append(el("b", "", "not run"));
      // beside the exit code, where the line is empty
      if (mark) foot.append(mark);
      box.append(foot);
    }
    return box;
  }

  // ------------------------------------------------------------------ a call, whole
  const kindOf = (e) => (e.tool === "moi_exec" ? "root" : e.read || e.tool === "moi_read" || e.tool === "moi_commands" ? "read" : e.tool === "moi_plan" ? "plan" : "change");
  const STAMP = { denied: ["DENIED", "nothing changed", " b"], expired: ["RAN OUT", "nothing changed", " b"] };
  /** The stamp of a call that the user answered, or let run out. */
  function stamp(e) {
    const [word, says, cls] = STAMP[e.state] || (e.approved && e.state === "done" ? ["APPROVED", "by you", ""] : []);
    if (!word) return null;
    const node = el("div", `stamp${cls}`, word);
    node.append(el("small", "", says));
    return node;
  }

  /** All that a call shows but its stamp. */
  function parts(e, o) {
    const box = el("div", `scene ${kindOf(e)} ${e.state}`), kind = kindOf(e);
    if (kind === "root") box.append(terminal(e, o.most));
    if (e.state === "waiting") {
      box.append(el("p", "say", `It waits for you, because ${e.why || "it needs your yes"}.`));
      if (e.changes) box.append(changes(e, o.most));
      if (e.until) box.append(drain(e, o.now));
      if (o.act) box.append(answer(e, o.act));
      return box;
    }
    if (e.reason) box.append(el("p", "quote", e.reason));
    if (kind === "root") return box;
    const bad = e.state === "failed" || e.problem;
    if (bad) box.append(el("p", "wrong", e.says || "It failed."));
    if (e.changes) {
      box.append(changes(e, o.most));
      if (kind === "plan") {
        const why = e.waits ? `It would wait for you, because ${e.waits}.` : bad ? "" : "Nothing is changed yet.";
        if (why) box.append(el("p", "say", why));
      }
    } else if (e.view && VIEWS[e.view.kind]) box.append(VIEWS[e.view.kind](e.view, o.most));
    else if (e.state === "running") {
      const wait = el("div", "bones");
      wait.append(el("i"), el("i"), el("i"));
      box.append(wait);
    } else if (!bad && (e.output || e.says)) {
      const said = String(e.output || e.says).split("\n"), text = el("div", "term pad", said.slice(0, o.most * 2).join("\n"));
      box.append(text);
      if (said.length > o.most * 2) box.append(more(said.length - o.most * 2));
    }
    if (e.asks) {
      const asks = el("div", "asks");
      asks.append(...e.asks.map((a) => el("p", "", a)));
      box.append(el("p", "say", "It asks:"), asks);
    }
    return box;
  }

  /** What a call shows. `o.most`: the most rows; `o.act`: what its buttons do, `null` where there are none; `o.now`: the server's clock. */
  function draw(e, o) {
    const box = parts(e, o), mark = kindOf(e) === "root" ? null : stamp(e);
    // the stamp lands to the right of what it is about
    const both = el("div", "beside");
    both.append(box);
    if (mark) both.append(mark);
    return both;
  }

  /** Make `old`, which is on the page, into `next`: what is the same in both stays as it is, so only
      what is new comes in, and what the user is typing is left alone. */
  const kind = (n) => `${n.nodeName} ${(n.getAttribute("class") || "").split(" ")[0]}`;
  function patch(old, next) {
    if (old.isEqualNode(next) || ["DIV drain", "DIV answer"].includes(kind(next))) return;
    if (!old.childElementCount || !next.childElementCount) {
      if (next.getAttribute("class")) old.setAttribute("class", next.getAttribute("class"));
      old.replaceChildren(...next.childNodes);
      return;
    }
    if (next.getAttribute("class")) old.setAttribute("class", next.getAttribute("class"));
    const had = [...old.children];
    let after = null;
    for (const n of [...next.children]) {
      const at = had.findIndex((h) => kind(h) === kind(n));
      let is = n;
      if (at >= 0) {
        // those passed over are gone
        had.splice(0, at).forEach((h) => h.remove());
        is = had.shift();
        patch(is, n);
      } else {
        n.style.setProperty("--i", 0);
        if (after) after.after(n);
        else old.prepend(n);
      }
      after = is;
    }
    had.forEach((h) => h.remove());
  }

  return { el, svg, button, plural, took, draw, patch, kindOf };
})();
