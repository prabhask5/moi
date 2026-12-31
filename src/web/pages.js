/* Home, Apps, MCP and Server's pages: each a function of how the server stands (`D`, what the server
   sends) and of what is chosen on this device (`ui`). ARCHITECTURE.md § The app (The pages).
   A page is { art, title, sub, end, body, back, right, acts }: app.js lays it out. */
import { GHOST, METRICS, RANGES, button, card, check, choice, code, coming, crowd, day, dot, facts, gap, graph, h2, left, list, measure, meter, most, one, row, says, series, small, state, step, timeLeft, toggle } from "./parts.js";
import { capital, clock, count, dayAndClock, dayOf, esc, named, plural, roughly, share, size, sizes, span, when } from "./words.js";

const grid = (columns, ...a) => `<div class="grid" style="--columns:${columns}">${a.flat().filter(Boolean).join("")}</div>`;
/** Two halves: under each other on a phone, side by side on a computer. */
const halves = (wide, a, b) => (wide ? `<div class="halves"><div>${a}</div><div>${b}</div></div>` : a + b);
const terminal = (command, k = 1) => `<div class="field mono command">${esc(command)}</div>${button("Open in Terminal", { b: 1, k, do: "terminal", on: command })}`;

// ------------------------------------------------------------------ what needs you
const isDown = (a) => a.state === "down";
const mutedWords = (a, now) => (a.muted_until === 0 ? "muted until it is up" : `muted for ${roughly(Math.max(60, a.muted_until - now + 59)).replace("60 min", "1 hour").replace(/^1 h$/, "1 hour")}`);
const muted = (a, now) => a.muted_until === 0 || a.muted_until > now;
const whyShort = (why) => why.replace(/\.$/, "").replace(/^./, (c) => c.toLowerCase());
export const need = (n, D, now, wide = false) => {
  const o = { key: `need-${n.id}`, cls: "need" };
  switch (n.kind) {
    case "approval":
      return row(small("sign", "b"), named(n.title), `${esc(n.who)} · ${span(n.until - now)} left`, button("See", { k: 1, go: `/approve/${n.id}` }), o);
    case "down": {
      const a = D.apps.find((x) => x.id === n.app);
      return row(small("bell", "b"), `${named(n.title)} is down`, a && muted(a, now) ? mutedWords(a, now) : `since ${when(n.since, now)} · ${esc(whyShort(n.why))}`, button("See", { k: 1, go: `/apps/${n.app}` }), o);
    }
    case "wrong":
      return row(small(n.icon || "loupe", n.inks || "a"), named(n.title), esc(n.note), n.command ? button("Fix it", { k: 1, do: "terminal", on: n.command }) : button("See", { k: 1, go: n.go }), o);
    default:
      if (wide) return row(small(n.icon || "scissors", "a"), named(n.title), esc(n.note), `<div class="two flush">${button(esc(n.yes.replace(/ it$/, "")), { do: "answer:yes", on: n.id })}${button(esc(n.no.replace(/ it$/, "")), { do: "answer:no", on: n.id })}</div>`, o);
      return card(`<div class="line">${small(n.icon || "scissors", "a")}<div class="grow"><b>${named(n.title)}</b><span class="quiet small">${esc(n.note)}</span></div></div><div class="two">${button(esc(n.yes), { do: "answer:yes", on: n.id })}${button(esc(n.no), { do: "answer:no", on: n.id })}</div>`, "pad r need", { key: `need-${n.id}` });
  }
};
const telephones = (n, wide) => {
  const most = Math.max(wide ? 6 : 4, Math.min(n, 8));
  return series(Array.from({ length: most }, (_, i) => ["phone", i < n ? "adcbeahf"[i] : GHOST]), 130, { cell: wide ? 4 : 2.8, fit: 1 });
};
const lately = (l, now) => row(small(l.icon, l.inks), esc(l.what), `${when(l.at, now)}${l.note ? ` · ${esc(l.note)}` : ""}`, "", { key: `late-${l.at}-${l.what}` });
const numbers = (D) => D.numbers || {};
const cores = (D) => [numbers(D).cores && plural(numbers(D).cores, "core", "cores"), numbers(D).heat != null && `${Math.round(numbers(D).heat)} °C`].filter(Boolean).join(", ");
const memoryOf = (D) => (numbers(D).mem_max ? `of ${Math.round(numbers(D).mem_max)} GB` : "");

export const home = ({ D, wide, now }) => {
  if (D.boot) return starting({ D, wide, now });
  const n = D.needs.length, down = D.apps.filter(wasDown).length;
  const sub = down === 0 ? (n ? "The server is well." : "The server is well.") : down === 1 ? "One app is down. The rest is well." : `${down} apps are down. The rest is well.`;
  const needs = D.needs.map((x) => need(x, D, now, wide));
  // on a computer up to three stand in one line; what has two buttons gets a little more room
  const line = n > 1 && n <= 3 ? `<div class="grid asked" style="--columns:${n};--asked:${D.needs.map((x) => (x.kind === "asks" ? "1.25fr" : "1fr")).join(" ")}">${needs.join("")}</div>` : grid(n === 1 ? 2 : 3, needs);
  const graphs = [graph("mem", { of: memoryOf(D), h: wide ? 104 : 92 }), graph("cpu", { of: cores(D), h: wide ? 104 : 92 })];
  const late = D.lately.slice(0, 3).map((l) => lately(l, now));
  return {
    art: telephones(n, wide),
    title: n ? plural(n, "thing needs you", "things need you") : "Nothing needs you",
    sub,
    body: `${n ? (wide ? line : list(needs)) : ""}<h2${n ? "" : ' class="first"'}>The server</h2>${wide ? grid(2, graphs) : list(graphs)}${late.length ? h2("Lately") + (wide ? grid(3, late) : list(late)) : ""}`,
  };
};
/** After a reboot, until every app answers. */
const starting = ({ D, wide, now }) => {
  const up = (a) => a.state === "up", all = D.apps.every((a) => up(a) || a.state === "stopped");
  return {
    art: crowd(D.apps.map((a) => ["box", up(a) ? a.inks : GHOST]), wide),
    title: all ? "Everything is up" : "The server is starting",
    sub: all ? `The server took ${span((D.boot.done || now) - D.boot.at)}.` : `It came back ${roughly(now - D.boot.at)} ago. ${now < D.boot.quiet_until ? `Nothing rings before ${clock(D.boot.quiet_until)}.` : "It should be back by now."}`,
    body: (wide ? (a) => grid(3, a) : list)(D.apps.map((a) => row(small("box", up(a) ? a.inks : GHOST), esc(a.name), up(a) ? "answers" : a.state === "stopped" ? "you stopped it" : a.state === "down" ? esc(whyShort(a.why || "it does not answer")) : "still starting", dot(up(a) ? "up" : a.state === "starting" ? "wait" : a.state === "stopped" ? "off" : "down"), { key: a.id }))),
  };
};
export const noPhone = ({ D, ui }) => ({
  still: true,
  art: one("phone", GHOST, 150, { cell: 4, fit: 1.05 }),
  title: "No phone can ring",
  sub: "No device gets moi's pushes any more, so a session's question would reach nobody.",
  body: says(`This ${esc(ui.device)}`, esc(D.settings.push_why || `Notifications are off for moi${ui.device === "iPhone" ? " in iOS Settings" : ""}.`), button("Turn them on", { b: 1, k: 1, do: "push:on" })),
});

/** What an address led to is not there: its picture without the colours, and the way on. */
const none = (picture, title, sub, back, wide) => ({ art: one(picture, GHOST, wide ? 190 : 170, { cell: 4.2, fit: 1.04, thin: 0.35 }), title, sub, body: `<div class="wideish">${button(`To ${back[1]}`, { b: 1, k: 1, go: back[0] })}</div>`, back });

// ------------------------------------------------------------------ apps
export const WHO = { you: "only you", anyone: "anyone", home: "at home" };
const who = (a) => esc(WHO[a.who] || a.who);
const inks = (a) => (["up", "unwatched"].includes(a.state) ? a.inks : GHOST);
const busy = (a) => a.state === "starting" || a.state === "updating" || !!a.work;
const MARK = { up: ["up", "up"], down: ["down", "down"], starting: ["wait", "starting"], updating: ["wait", "updating"], stopped: ["off", "stopped"], unwatched: ["off", "not watched"] };
export const appState = (a) => state(...(MARK[a.state] || MARK.down));
const box = (a) => ({ ...(a.state === "starting" || a.state === "updating" ? { wait: 1, takes: a.state === "updating" ? 60 : 15 } : {}), ...(a.state === "down" ? { fell: 1 } : {}) });
const gb = (n) => (n == null ? "–" : n < 1 ? `${Math.round(n * 1000)} MB` : `${n.toFixed(1)} GB`);
const percent = (n) => (n == null ? "–" : `${Math.round(n)} %`);
/** 0.4 %, 12 % */
const finely = (n) => (n == null ? "–" : `${n < 10 ? +n.toFixed(1) : Math.round(n)} %`);
/** Down, or on its way back from it. */
const wasDown = (a) => isDown(a) || (!!a.work && a.since != null);
const line = (a, now) => {
  if (a.state === "stopped") return "You stopped it. Nobody can open it.";
  if (wasDown(a)) return `${esc((a.why || "It does not answer").replace(/\.$/, ""))} since ${when(a.since, now)}.${muted(a, now) ? ` ${capital(mutedWords(a, now))}.` : ""}`;
  if (a.next) return `${esc(a.next)} is ready${a.version ? `, you have ${esc(a.version)}` : ""}.`;
  return "";
};
/** What an app is going through: the step it is at, and how far. */
const work = (a) => `<div class="work" data-k="work"><div class="foot quiet small"><span>${esc(a.work?.step || "Starting it")}</span><span></span></div>${meter(a.work?.done ?? 0)}</div>`;
const mute = (a, now) => (muted(a, now) ? button("Ring again", { do: "ring", on: a.id }) : button("Mute", { do: "mute", on: a.id }));
/** Only what runs in containers of the server can be stopped and started; what runs in devbox has its own page. */
const runs = (a) => a.containers !== 0;
const inDevbox = (a, D) => !!D.devbox?.names?.includes(a.address);
const where = (a, D) => (inDevbox(a, D) ? "Runs in devbox." : "Runs on the server itself.");
const elsewhere = (a, D) => (inDevbox(a, D) ? button("Open devbox", { go: "/server/devbox" }) : "");
const appCard = (a, now, D) => {
  const l = line(a, now);
  const buttons = !runs(a) ? elsewhere(a, D) + (a.state === "down" ? mute(a, now) : "") : a.state === "stopped" ? button("Start", { k: 1, do: "start", on: a.id }) : a.state === "down" ? button("Restart", { k: 1, do: "restart", on: a.id }) + mute(a, now) : (a.next && a.updates ? button("Update", { k: 1, do: "update", on: a.id }) : "") + button("Restart", { do: "restart", on: a.id });
  return `<div class="card app r" data-k="app-${a.id}" data-go="/apps/${a.id}" role="link" tabindex="0"><div class="line">${one("box", inks(a), 52, { w: 52, cell: 1.9, fit: 1, off: [1, 0.8], ...box(a) })}<div class="grow"><b>${esc(a.name)}</b><span class="quiet small">${[named(a.address), who(a)].filter(Boolean).join(" · ")}</span></div>${appState(a)}</div>${day(a.day)}<div class="foot quiet small"><span>last 24 hours</span><span>${share(a.up24)}</span></div><div class="foot more"><span>${l || (a.memory == null && !runs(a) ? where(a, D) : `${gb(a.memory)} memory`)}</span>${l || a.memory == null && !runs(a) ? "" : `<span>${percent(a.cpu)} processor</span>`}</div>${busy(a) ? work(a) : buttons && `<div class="two">${buttons}</div>`}</div>`;
};
/** Which ones moi can't call up: one by its name, more by how many. */
const offs = (off) =>
  off.length === 1 ? `${esc(off[0].name)} is ${off[0].state === "unwatched" ? "not watched" : off[0].state}.` : `${[["stopped", "stopped"], ["starting", "starting"], ["unwatched", "not watched"]].map(([s, words]) => [off.filter((a) => a.state === s).length, words]).filter(([k]) => k).map(([k, words]) => `${k} ${k === 1 ? "is" : "are"} ${words}`).join(", ")}.`;
export const apps = ({ D, ui, wide, now }) => {
  const down = D.apps.filter(wasDown).length, n = D.apps.length, ready = D.apps.filter((a) => a.next && a.updates).length, working = !!ui?.updates || D.apps.some((a) => a.state === "updating"), off = D.apps.filter((a) => ["stopped", "unwatched"].includes(a.state) || (a.state === "starting" && !wasDown(a)));
  const sorted = [...D.apps].sort((a, b) => wasDown(b) - wasDown(a) || a.order - b.order);
  return {
    art: n ? crowd(sorted.map((a) => ["box", inks(a), box(a)]), wide) : "",
    title: !n ? "No app has a name yet" : down ? `${down} of ${n} ${down === 1 ? "is" : "are"} down` : off.length ? `${n - off.length} of ${n} ${n - off.length === 1 ? "is" : "are"} up` : n === 1 ? "It is up" : `All ${n} are up`,
    sub: !n ? "Give one a name, and it is here." : `${off.length && !down ? `${offs(off)} ` : ""}${ready ? plural(ready, "update is ready", "updates are ready") : "Everything is up to date"}`,
    end: ready && !working ? button("Update all", { k: !down && !wide, do: "update:all" }) : "",
    body: !n ? says("A name for an app", "This gives a running app an address, for you, for others or at home.", terminal("moi route add")) : wide ? grid(3, sorted.map((a) => appCard(a, now, D))) : list(sorted.map((a) => appCard(a, now, D))),
  };
};
export const app = ({ D, wide, now, arg }) => {
  const a = D.apps.find((x) => x.id === arg);
  if (!a) return none("box", "No app has this name", "It may have been removed.", ["/apps", "Apps"], wide);
  const top = busy(a) ? card(work(a)) : a.state === "down" ? says(runs(a) ? "Restart it" : "It does not answer", esc(a.down_note || "It may come back by itself."), [runs(a) ? button("Restart", { k: 1, do: "restart", on: a.id }) : elsewhere(a, D), mute(a, now)]) : a.next && a.updates && a.state !== "stopped" ? says(`${esc(a.version)} → ${esc(a.next)}`, "Its data is copied first. About a minute.", button("Update", { b: 1, k: 1, do: "update", on: a.id })) : "";
  const was = card(`${day(a.day)}<div class="foot quiet small"><span>last 24 hours</span><span>${share(a.up24)}</span></div><div class="foot quiet small near"><span>last 30 days</span><span>${share(a.up30, 2)}</span></div>`);
  const graphs = list(...["ping", "amem", "acpu"].filter((m) => !(a.no || []).includes(m)).map((m) => graph(m, { app: a.id, h: 74, of: m === "ping" ? (a.state === "unwatched" ? "not asked now" : "asked every minute") : "" })));
  const about = facts([["Address", named(a.address)], ...(a.home && a.home !== a.address ? [["At home", esc(a.home)]] : []), ["Who may open it", who(a)], ["Version", esc(a.version)], ["Runs", a.containers == null ? null : !runs(a) ? where(a, D).slice(5, -1) : plural(a.containers, "container", "containers")], ["Backed up", a.backed_up ? dayAndClock(a.backed_up, now) : a.fungible ? "no, it can be made again" : null], ["Named by", a.by && a.by !== "moi" ? esc(a.by) : null]]);
  const buttons = `<div class="two apart">${!runs(a) ? elsewhere(a, D) : (a.state === "stopped" ? button("Start", { do: "start", on: a.id }) : button("Restart", { do: "restart", on: a.id }) + button("Stop", { do: "stop", on: a.id }))}${a.monitor === false ? "" : button(a.state === "unwatched" ? "Watch again" : "Stop watching", { do: a.state === "unwatched" ? "watch" : "unwatch", on: a.id })}</div>`;
  const l = busy(a) ? `Away for about ${a.state === "updating" ? "a minute" : "20 seconds"}.` : line(a, now) || (a.up_since ? `Up for ${roughly(now - a.up_since)}.` : "");
  return {
    art: one("box", inks(a), wide ? 190 : 170, { cell: 4.2, fit: 1.06, ...box(a) }),
    title: esc(a.name),
    sub: l,
    end: appState(a),
    body: halves(wide, `${top}${top ? gap : ""}${was}${wide ? "" : gap}${wide ? h2("About it") + about + (busy(a) ? "" : buttons) : ""}`, `${graphs}${wide ? "" : h2("About it") + about + (busy(a) ? "" : buttons)}`),
    back: ["/apps", "Apps"],
  };
};

// ------------------------------------------------------------------ MCP
const LEVEL = { read: ["loupe", "c"], plan: ["bulb", "b"], write: ["pencil", "d"], exec: ["match", "g"] };
/** What stands in the picture of Activity where there are not ten calls yet. */
const KINDS = ["tag", "loupe", "box", "match", "bell", "safe", "computer", "door", "pencil", "ticket"];
const openNow = (w, now) => (w.kind === "root" ? row(small("match", "g"), `${esc(w.name)} has root`, `${span(w.until - now)} left`, button("End", { do: "end:root", on: w.grant }), { key: `root-${w.grant}`, go: `/mcp-sessions/${w.grant}/root` }) : row(small("pencil", "d"), `${esc(w.name)} writes without asking`, `${span(w.until - now)} left · ${plural(w.changes, "change", "changes")}`, button("End", { do: "end:writes", on: w.grant }), { key: `writes-${w.grant}`, go: `/mcp-sessions/${w.grant}/writes` }));
const call = (c, now) => row(small(c.icon, c.inks), esc(c.command), `${when(c.at, now)} · ${esc([c.who, c.note].filter(Boolean).join(" · "))}`, "", { key: `call-${c.id}` });
/** Claude, ChatGPT: the names without the devices they are on. */
const whom = (L) => [...new Set(L.map((g) => esc(g.name.split(",")[0])))].join(", ").replace(/, ([^,]*)$/, " and $1");
export const mcp = ({ D, ui, wide, now }) => {
  const L = D.mcp.grants, activity = ui.choice.mcp === 1, W = D.mcp.windows, calls = D.mcp.calls || [];
  const sessions = list(L.map((g) => row("", esc(g.name), `${g.level} · ${roughly(g.until - now)} left`, button("End", { do: "end:grant", on: g.id }), { key: `grant-${g.id}`, cls: "grant" })));
  const windows = W.length ? h2("Open now") + list(W.map((w) => openNow(w, now))) : "";
  const candidates = L.filter((g) => g.level === "exec" && !W.some((w) => w.kind === "root" && w.grant === g.id));
  const root = !candidates.length ? "" : `${h2("Root on this server")}${card(`<p class="quiet lower">Off. While it is on, that session's commands run as root without asking.</p>${choice(["1 hour", "4 hours", "12 hours"], ui.choice.root ?? 1, "root")}${candidates.map((g) => button(`Turn it on for ${esc(g.name)}`, { b: 1, k: 1, do: "root", on: g.id })).join("")}`, "pad root")}`;
  const add = `${h2("Add a chat")}${card(`<p class="quiet lower">In Claude or ChatGPT, add a connector with this address.</p><div class="field mono" role="button" tabindex="0" title="Copy" data-do="copy:address">${esc(D.mcp.address)}</div>`)}`;
  const pick = choice(["Sessions", "Activity"], activity ? 1 : 0, "mcp");
  const waits = D.pages === "mcp" && D.needs.length ? list(D.needs.map((n) => need(n, D, now))) + h2("Sessions") : "";
  return {
    art: activity ? `<div class="series" style="--n:5">${KINDS.map((k, i) => (calls[i] ? [calls[i].icon, calls[i].inks] : [k, GHOST])).map(([n, v]) => one(n, v, wide ? 95 : 65, { cell: wide ? 3 : 2.2, fit: 1 })).join("")}</div>` : !L.length ? series(["read", "write", "exec"].map((l) => [LEVEL[l][0], GHOST]), wide ? 190 : 130, wide ? { cell: 5 } : {}) : series(L.slice(0, 8).map((g) => [...LEVEL[g.level], { key: esc(g.id) }]), wide ? 190 : 130, wide ? { cell: 5 } : {}),
    title: activity ? "What they did" : L.length ? plural(L.length, "session can use moi", "sessions can use moi") : "Nobody can use moi",
    sub: activity ? "Every call, newest first. Changes are in Logs too." : L.length ? `${whom(L)}, ${L.length > 1 ? "each " : ""}with what you let it do.` : "Claude or ChatGPT, once you let one in.",
    end: wide ? `<div class="pick">${pick}</div>` : "",
    body: `${wide ? "" : `${pick}<div class="under"></div>`}${activity ? (calls.length ? (wide ? grid(2, calls.map((c) => call(c, now))) : list(calls.map((c) => call(c, now)))) : card('<p class="quiet">Nothing yet.</p>')) : halves(wide, `${waits}${sessions}${wide ? add : ""}`, `${windows}${root}${wide ? "" : add}`)}`,
  };
};
const grantOf = (D, id, kind) => D.mcp.windows.find((w) => w.grant === id && w.kind === kind);
const ended = (what, picture, wide) => none(picture, `This ${what} has ended`, "What was done in it is in Activity and in Logs.", ["/mcp-sessions", "MCP"], wide);
export const root = ({ D, ui, wide, now, arg }) => {
  const w = grantOf(D, arg, "root");
  if (!w) return ended("root window", "match", wide);
  const lines = (ui.feed || []).map((c) => `<div class="ln" data-k="c${c.id}"><span class="quiet">${c.running ? "now" : clock(c.at)}</span><span class="cmd">${esc(c.command)}</span>${c.running ? step("run") : `<span class="x${c.exit ? " bad" : ""}">${c.exit}</span>`}</div>`);
  return {
    art: one("match", "g", wide ? 190 : 200, { cell: 4.2, fit: 0.96 }),
    title: `${esc(w.name)} has root`,
    sub: "Every command shows here as it runs, and is kept in Logs.",
    body: `${timeLeft(w.until, w.until - w.from, now, (t) => `${t} left`, `until ${clock(w.until)}`, wide ? 64 : 40)}${lines.length ? `<div class="tm">${lines.join("")}</div>` : ui.feed ? `<p class="quiet over">Nothing has run yet.</p>` : gap + coming("Reading what ran", 2)}`,
    back: ["/mcp-sessions", "MCP"],
    right: '<span class="chip full">root is on</span>',
    acts: button("End it now", { b: 1, k: 1, do: "end:root", on: arg }),
  };
};
export const writes = ({ D, ui, wide, now, arg }) => {
  const w = grantOf(D, arg, "write");
  if (!w) return ended("write window", "pencil", wide);
  const feed = ui.feed || [];
  return {
    art: one("pencil", "d", wide ? 190 : 180, { cell: 4.2, fit: 1.02 }),
    title: `${esc(w.name)} writes without asking`,
    sub: `You opened this at ${clock(w.from)}${w.why ? `, ${esc(w.why)}` : ""}.`,
    body: `${timeLeft(w.until, w.until - w.from, now, (t) => `${t} left`, `until ${clock(w.until)}`, wide ? 64 : 40)}${h2("Done in this window")}${feed.length ? list(feed.map((c) => row(small(c.icon, c.inks), esc(c.command), `${c.running ? "now" : clock(c.at)}${c.note ? ` · ${esc(c.note)}` : ""}`, c.running ? step("run") : c.undo ? code(c.undo) : "", { key: `w${c.id}` }))) : ui.feed ? '<p class="quiet">Nothing yet.</p>' : coming("Reading what it did", 2)}<p class="quiet small over">Root, secrets, an undo, an answer that is yours and data gone for good still ask you.</p>`,
    back: ["/mcp-sessions", "MCP"],
    right: "",
    acts: button("1 hour more", { b: 1, do: "more", on: arg }) + button("End it now", { b: 1, k: 1, even: 1, do: "end:writes", on: arg }),
  };
};

// ------------------------------------------------------------------ server
const worst = (checks = []) => (checks.some((c) => c.state === "down") ? "down" : "up");
const cards = (D, now) => {
  const s = D.secrets, refused = s?.list.filter((x) => x.state === "refused").length || 0, b = D.backups, d = D.devbox, g = D.adguard, m = D.metrics;
  return [
    m && ["metrics", "Metrics", numbers(D).mem == null && numbers(D).cpu == null ? "nothing measured yet" : `${gb(numbers(D).mem)}, ${percent(numbers(D).cpu)}`, "bricks", "a", worst(m.checks)],
    b && ["backups", "Backups", b.running ? "running now" : b.failed ? "last night's failed" : b.last ? dayAndClock(b.last, now) : "none yet", "safe", "h", b.failed || worst(b.checks) === "down" ? "down" : "up"],
    g && ["adguard", "AdGuard", g.state === "works" ? `${percent(g.blocked_share * 100)} blocked` : "set up wrong", "door", g.state === "works" ? "d" : GHOST, g.state === "works" ? worst(g.checks) : "down"],
    s && ["secrets", "Secrets", refused ? (amiss(s.list).includes("not set") ? amiss(s.list) : `${refused} ${refused === 1 ? "is" : "are"} refused`) : !s.list.length ? "none kept" : s.list.length === 1 ? "it works" : `all ${s.list.length} work`, "envelope", "c", refused ? "down" : "up"],
    ["logs", "Logs", D.logs.today ? `${plural(D.logs.today, "change", "changes")} today` : "nothing today", "pencil", "b", ""],
    d && ["devbox", "devbox", d.state === "awake" ? "awake" : d.state === "waking" ? "waking" : d.state === "down" ? "doesn't answer" : "asleep", "computer", d.state === "awake" ? "e" : GHOST, d.state === "awake" ? "up" : d.state === "down" ? "down" : d.state === "waking" ? "wait" : "off"],
  ].filter(Boolean);
};
/** What is wrong with the secrets: "2 refused, 1 not set". */
const amiss = (list) => {
  const never = list.filter((s) => s.state === "refused" && s.never).length, refused = list.filter((s) => s.state === "refused").length - never;
  return [refused && `${refused} refused`, never && `${never} not set`].filter(Boolean).join(", ");
};
const TITLES = { secrets: "One secret is refused", backups: "The last backup failed", adguard: "AdGuard is set up wrong", metrics: "A check fails", devbox: "devbox doesn't answer" };
export const server = ({ D, wide, now }) => {
  const all = cards(D, now), bad = all.filter((c) => c[5] === "down");
  return {
    top: true,
    title: !bad.length ? "The server is well" : bad.length === 1 ? (/not set/.test(bad[0][2]) ? "A secret is missing" : bad[0][0] === "secrets" && !/^1 /.test(bad[0][2]) ? "Secrets are refused" : TITLES[bad[0][0]]) : `${bad.length} things are wrong`,
    sub: `Up ${roughly(now - D.up_since)}. moi looked ${roughly(now - D.looked)} ago.`,
    body: `<div class="hubs">${all.map(([go, t, s, n, v, k]) => `<div class="card hub r" data-k="hub-${go}" data-go="/server/${go}" role="link" tabindex="0">${one(n, v, wide ? 190 : 96, { cell: 2.5, fit: 1.08 })}<div class="hub-words"><div class="line close"><b class="grow">${t}</b>${k ? dot(k) : ""}</div><span class="quiet small">${esc(s)}</span></div></div>`).join("")}</div>`,
  };
};
const BACK = ["/server", "Server"];
const checks = (l, now, wide) => (l?.length ? h2("Checks") + (wide ? grid(2, l.map((c) => check(c, now))) : list(l.map((c) => check(c, now)))) : "");
export const metrics = ({ D, ui, wide, now }) => {
  const m = D.metrics, beszel = m.source === "beszel", r = beszel || ui.choice.range < 2 ? ui.choice.range ?? 1 : 1, own = !beszel;
  const pick = choice(RANGES.map((x) => x.says), r, "range", own ? [2, 3] : []);
  const need = says("7 and 30 days need Beszel", "moi itself remembers the last 24 hours of the server.", terminal("moi init beszel"));
  const g = (k, h, of, title) => graph(k, { range: r, h, of, title });
  const disks = card(`<h2>Disks</h2>${m.disks.map((d) => measure(d.name, sizes(d.used, d.size), d.used / d.size, wide ? 34 : 38)).join("")}`, "box");
  const top = Math.max(0.1, ...(m.by_memory || []).map((x) => x[1])) * 1.75, hot = Math.max(0.5, ...(m.by_cpu || []).map((x) => x[1])) * 2, k = wide ? 3 : 5;
  const byMemory = m.by_memory?.length ? card(`<h2>Memory by app</h2>${m.by_memory.slice(0, k).map(([n, v]) => measure(n, `${gb(v)}`, v / top, wide ? 52 : 38)).join("")}`, "box") : "";
  const byCpu = m.by_cpu?.length ? card(`<h2>Processor by app</h2>${m.by_cpu.slice(0, wide ? 3 : 4).map(([n, v]) => measure(n, finely(v), v / hot, wide ? 52 : 38)).join("")}`, "box") : "";
  const cpu = D.numbers?.cores ? plural(D.numbers.cores, "core", "cores") : "", heat = D.numbers?.heat != null ? g("heat", wide ? 84 : 74, `warm from ${m.warm || 75}`) : "";
  const speed = D.numbers?.disk != null ? g("disk", wide ? 84 : 74, "read and written") : "";
  return {
    top: true,
    title: "Metrics",
    sub: "Live while you look.",
    end: wide ? `<div class="pick far">${pick}</div>` : "",
    body: wide
      ? `${own ? need + gap : ""}${grid(2, g("mem", 120, memoryOf(D)), g("cpu", 120, cpu))}${gap}${grid([heat, speed, disks].filter(Boolean).length, heat, speed, disks)}${byMemory ? gap + grid(2, byMemory, byCpu) : ""}${checks(m.checks, now, wide)}`
      : `${pick}<div class="under"></div>${list(own && need, g("mem", 104, memoryOf(D)), g("cpu", 104, cpu), heat, disks, speed, byMemory, byCpu)}${checks(m.checks, now, wide)}`,
    back: BACK,
  };
};
const STEPS = ["haec"];
export const backups = ({ D, wide, now }) => {
  const b = D.backups, run = b.running, f = b.failed;
  const art = series([0, 1, 2, 3].map((i) => ["safe", (run ? i < run.done : f ? i < f.done : b.last) ? STEPS[0][i] : GHOST]), wide ? 150 : 118);
  const old = (b.runs || []).map((r) => row(small("safe", r.ok === false ? GHOST : "h"), capital(dayAndClock(r.at, now)), [size(r.size), r.by ? `by ${esc(r.by)}` : r.took != null && span(r.took)].filter(Boolean).join(" · "), dot(r.ok === false ? "down" : "up"), { key: `run-${r.at}` }));
  const before = old.length ? h2("The last ones") + list(old) : "";
  if (run)
    return {
      art,
      title: "Backing up",
      sub: `${run.done} of ${run.steps.length} done. You can close this.`,
      body: `${list(run.steps.map((s, i) => row(step(i < run.done ? "on" : i === run.done ? "run" : ""), esc(s.name), esc(s.note), "", { key: `step-${i}` })))}${gap}${left(run.share, run.left != null ? `about ${roughly(run.left)} left` : esc(run.steps[run.done]?.name || ""), run.bytes ? sizes(...run.bytes) : "", wide ? 64 : 40)}`,
      back: BACK,
    };
  if (f)
    return {
      art,
      title: esc(f.title),
      sub: esc(f.says),
      end: button("Try again", { k: 1, do: "backup" }),
      body: `${list(f.steps.map((s, i) => row(step(i < f.done ? "on" : i === f.done ? "bad" : ""), esc(s.name), esc(s.note), "", { key: `step-${i}` })))}${before}${checks(b.checks, now, wide)}`,
      back: BACK,
    };
  if (!b.last) return { art, title: "No backup yet", sub: "The first one is made tonight.", end: button("Back up now", { k: 1, do: "backup" }), body: checks(b.checks, now, wide), back: BACK };
  return {
    art,
    title: "Backed up",
    sub: `${now - b.last < 300 ? "Just now" : dayOf(b.last, now) ? `${capital(dayOf(b.last, now))} at ${clock(b.last)}` : `Today at ${clock(b.last)}`}, ${b.away ? "here and away" : "on this server only"}.`,
    end: button("Back up now", { k: 1, do: "backup" }),
    body: halves(wide, `${facts([["Copied", [size(b.size), b.databases && plural(b.databases, "database", "databases")].filter(Boolean).join(", ")], ["Kept", esc(b.kept)], ["Next", b.next ? dayAndClock(b.next, now) : null]])}${wide ? checks(b.checks, now) : ""}`, `${before}${wide ? "" : checks(b.checks, now)}`),
    back: BACK,
  };
};
const doors = (v) => series([["door", v || "d"], ["door", v || "a"], ["door", v || "c"]], 118);
export const adguard = ({ D, wide, now }) => {
  const g = D.adguard;
  if (g.state !== "works") return { art: doors(GHOST), title: "AdGuard is set up wrong", sub: esc(g.wrong.says), body: says(esc(g.wrong.title), esc(g.wrong.note), terminal(g.wrong.command)), back: BACK };
  return {
    art: doors(),
    title: "AdGuard",
    sub: "Every address your house asks for.",
    end: state("up", "works"),
    body: halves(wide, `${list(graph("dns", { h: 84, of: `${count(g.blocked)} of ${count(g.questions)} questions today` }), facts([["Answers in", g.answers == null ? null : `${g.answers < 10 ? +g.answers.toFixed(1) : Math.round(g.answers)} ms`], ["Devices", g.devices == null ? null : `${g.devices} today`]]))}`, `${g.most.length ? h2("Blocked most") + card(most(g.most.slice(0, 6)), "box") : ""}${checks(g.checks, now)}`),
    back: BACK,
  };
};
export const secrets = ({ D, ui, wide, now }) => {
  const L = D.secrets.list, refused = L.filter((s) => s.state === "refused").length, shown = ui.shown;
  const one = (s) => {
    if (shown?.id === s.id)
      return card(`<div class="line">${small("envelope", "a")}<div class="grow"><b>${esc(s.name)}</b><span class="quiet small">${esc(s.used_by)}</span></div></div><div class="field mono value" data-own></div><div data-own class="hides">${left(1, "hides in 30 s", "", 38)}</div><div class="two">${button("Copy", { do: "copy:secret" })}${button("Replace", { go: `/server/secrets/${s.id}` })}${button("Hide", { do: "hide" })}</div>`, "pad r shown", { key: `secret-${s.id}` });
    return s.state === "refused" ? row(small("envelope", "b"), esc(s.name), `${esc(s.used_by)} · ${s.never ? "not set yet" : `refused since ${when(s.since, now)}`}`, button(s.never ? "Set" : "Replace", { k: 1, go: `/server/secrets/${s.id}` }), { key: `secret-${s.id}` }) : row(small("envelope", "h"), esc(s.name), esc(s.used_by), `${dot(s.state === "works" ? "up" : "off")}${s.never ? "" : button("Show", { do: "show", on: s.id })}`, { key: `secret-${s.id}` });
  };
  return {
    art: series([["envelope", "a"], ["envelope", "h"], ["envelope", "c"]], 118),
    title: refused ? `${plural(L.length, "secret", "secrets")}, ${amiss(L)}` : L.length === 1 ? "The one secret works" : `All ${L.length} secrets work`,
    sub: `Showing one asks for your ${D.settings.passcode ? "passcode" : "passkey"} every time. The keys to your backups are never here.`,
    body: wide ? grid(2, L.map(one)) : list(L.map(one)),
    back: BACK,
  };
};
const permissions = (r) => (r.link ? `<p class="small over"><a href="${esc(r.link)}" target="_blank" rel="noopener noreferrer">Make one with these filled in</a></p>` : "");
/** A secret that is typed: on its own page, and in an approval that needs one. */
export const typed = (r, name = "secret") => card(`<b>${esc(r.label)}</b><p class="quiet small under">${esc(r.permissions || "")}</p><input class="field mono" type="password" name="${esc(name)}" aria-label="${esc(r.label)}" autocomplete="off" autocapitalize="off" spellcheck="false">${permissions(r)}<p class="small bad" data-error></p>`);
export const replace = ({ D, arg, ui, wide }) => {
  const s = D.secrets.list.find((x) => x.id === arg);
  if (!s) return none("envelope", "moi has no such secret", "What it needs is asked for when it is needed.", ["/server/secrets", "Secrets"], wide);
  const r = s.replace;
  return {
    art: one("envelope", "h", 190, { cell: 4.8, fit: 1.05 }),
    title: ui.saved === arg ? "It works" : esc(r.title),
    sub: esc(r.why),
    body: `${typed(r)}<p class="quiet over">moi tries it first. The old one stays until the new one works.</p>`,
    back: ["/server/secrets", "Secrets"],
    right: "",
    acts: button("Try it and save", { b: 1, k: 1, do: "save", on: arg }),
  };
};
export const logs = ({ D, ui, wide, now }) => {
  const jobs = ui.choice.logs === 1, L = D.logs;
  const change = (c) => {
    const over = c.undone || c.undoing, open = ui.change === c.id, more = c.before || c.after, tag = more ? "button" : "div";
    const whole = !open ? "" : `<div class="unfold">${[["Before", c.before], ["Now", c.after || (c.before ? "Gone" : "")], ["Why", c.why]].filter(([, t]) => t).map(([k, t]) => `<div><span class="quiet small">${k}</span><p>${esc(t)}</p></div>`).join("")}</div>`;
    return `<div class="card r change${open ? " open" : ""}" data-k="change-${esc(c.id)}"${more ? ` data-do="change" data-on="${esc(c.id)}"` : ""}><div class="line">${small(c.icon, over ? GHOST : c.inks)}<${tag} class="grow tell"${more ? ` data-do="change" data-on="${esc(c.id)}" aria-expanded="${open}"` : ""}><b>${over ? `<s>${esc(c.what)}</s>` : esc(c.what)}</b>${c.why && !open ? `<span class="quiet small cause">${esc(c.why)}</span>` : ""}<span class="quiet small">${c.undone ? `undone ${now - c.undone < 120 ? "just now" : when(c.undone, now)}, by you` : `${when(c.at, now)} · ${esc(c.who)}`}</span></${tag}>${c.undo && !c.undone ? button("Undo", { do: "undo", on: c.undo, off: c.undoing }) : ""}</div>${whole}</div>`;
  };
  const job = (j) => row(dot(j.ok ? "up" : "down"), esc(j.name), `${capital(when(j.at, now))} · ${esc(j.note)}`, "", { key: `job-${j.name}` });
  const all = jobs ? L.jobs.map(job) : L.changes.map(change);
  return {
    art: series([["pencil", "d"], ["pencil", "a"], ["pencil", "c"]], 104),
    title: jobs ? "Jobs" : L.today ? `${plural(L.today, "change", "changes")} today` : "No change today",
    sub: jobs ? "What moi ran by itself, and how it ended." : "What changed, why, and who asked.",
    body: `${choice(["Changes", "Jobs"], jobs ? 1 : 0, "logs")}<div class="under"></div>${all.length ? (wide ? grid(2, all) : list(all)) : card('<p class="quiet">Nothing yet.</p>')}${!jobs && L.more ? `<div class="over">${button("Earlier ones", { b: 1, do: "earlier" })}</div>` : ""}`,
    back: BACK,
  };
};
export const devbox = ({ D, wide, now }) => {
  const d = D.devbox, awake = d.state === "awake", waking = d.state === "waking", busy = waking ? 10 : d.updating ? 60 : 0;
  const G = (b) => Math.round((b / 1073741824) * 10) / 10;
  return {
    art: one("computer", awake ? "e" : GHOST, 190, { cell: 4.6, fit: 1.04, ...(busy ? { wait: 1, takes: busy } : {}) }),
    title: d.state === "down" ? "devbox doesn't answer" : `devbox is ${waking ? "waking up" : d.updating ? "being updated" : awake ? "awake" : "asleep"}`,
    sub: d.state === "down" ? esc(d.why || "") : waking ? "Its memory comes back as it was." : d.updating ? "What runs in it comes back afterwards." : awake ? `Since ${d.since ? when(d.since, now) : "a moment ago"}.` : `Since ${now - d.since < 86400 ? clock(d.since) : when(d.since, now)}. It wakes when you use it.`,
    end: state(busy ? "wait" : awake ? "up" : d.state === "down" ? "down" : "off", waking ? "waking" : d.updating ? "updating" : d.state),
    body: halves(wide, `${waking ? card(coming("Waking it", 10)) + gap : d.updating ? card(coming(`Updating it to ${esc(d.next || "the newest")}`, 60)) + gap : ""}<div class="two flush lower">${button(awake ? "Put it to sleep" : "Wake it", { b: 1, k: 1, do: awake ? "sleep" : "wake", off: !!busy })}</div>${!d.updating && (d.next || d.updated) ? row(small("ticket", d.updated ? "a" : "d"), d.next ? `${esc(d.version)} → ${esc(d.next)}` : esc(d.version), d.updated ? "updated just now" : `ready since ${when(d.next_since, now).replace(/^\d.*/, "today")}`, d.next ? button("Update", { do: "devbox:update", off: waking }) : "", { key: "devbox-update" }) + gap : ""}${facts([["Memory", ["asleep", "waking"].includes(d.state) ? "none while it sleeps" : d.state === "down" && !d.memory[0] ? null : d.memory[1] ? `${G(d.memory[0])} of ${G(d.memory[1])} GB` : `${G(d.memory[0])} GB`], ["Disk", d.disk[1] ? `${G(d.disk[0])} of ${G(d.disk[1])} GB` : null], ["Opens at", esc(d.names.join(", "))], ["At home", esc((d.home || []).join(", "))]])}`, checks(d.checks, now)),
    back: BACK,
  };
};

export { METRICS };
