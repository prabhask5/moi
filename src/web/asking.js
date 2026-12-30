/* What asks something of the user: an approval, setting a device up, and a chat that wants to use moi. Where a
   passcode is typed, the page is a `gate` (gate.js). ARCHITECTURE.md § The app (The pages). */
import { GHOST, button, card, choice, code, h2, icon, left, list, one, row, series, small, step, timeLeft } from "./parts.js";
import { print } from "./dots.js";
import { typed } from "./pages.js";
import { stamp } from "./stamp.js";
import { capital, clock, esc, named, plural, span, stamped } from "./words.js";

const PROOF = ["pa", "pb", "pc"], FULL = ["a", "e", "c"];
const HOME = ["/", "Home"];
/** One print for each change: white while it is planned, in its inks when it is made, dots when it won't be. */
const each = (changes, wide, h, inks, more = () => ({})) => {
  const some = changes.length ? changes : [{ icon: "match" }], n = some.length, lines = n <= 4 ? 1 : 2, across = Math.ceil(n / lines);
  const each = lines === 1 ? h : Math.round(h * 0.6);
  return `<div class="series" style="--n:${across}">${some.map((c, i) => print(c.icon, inks(i, c), each, { fit: 0.96, ...(wide ? { cell: 4.6 } : lines === 2 ? { cell: 2.3 } : {}), ...more(i, c) })).join("")}</div>`;
};
const change = (c, mark, end = "") => row(mark, named(c.what), esc(c.note), end, { key: c.id });
/** What moi does if the user says yes: a command of root's stands whole, as it will run; a change is a line. */
const wants = (a, plan, moved = "") =>
  a.root ? `${h2("The command, whole")}<pre class="card pad mono whole" tabindex="0">${esc(a.command)}</pre>` : `${h2(moved ? "What changes now" : "What changes")}${plan}`;
/** What the session answered in the user's place, each beside the question moi asked. */
const answered = (a) => {
  const given = (a.answers || []).filter((x) => x.given);
  return given.length ? `${h2(`What ${esc(a.who.split(",")[0])} answered`)}${list(given.map((x, i) => row("", esc(x.question), `“${esc(x.answer)}”`, "", { key: `answer-${i}` })))}` : "";
};
const about = (a, id = "") => `Asked by <b class="in">${esc(a.who)}</b> at ${clock(a.at)}${id}`;
const nothing = "then nothing happens";
const undoable = (a) => (a.undoable === false ? " It can't be undone." : " Each change can be undone.");
export const approval = ({ D, ui, wide, now, arg }) => {
  const a = ui.approval;
  if (!a || a.id !== arg)
    return {
      art: series([0, 1, 2].map(() => ["sign", GHOST, { wait: 1 }]), 130),
      skeleton: true,
      body: `<div class="ht" style="height:32px;width:78%"></div><div class="ht" style="height:32px;width:52%;margin-top:8px"></div><div class="ht" style="height:16px;width:88%;margin:14px 0 26px"></div>${list([1, 2, 3].map(() => '<div class="ht" style="height:62px;border-radius:16px"></div>'))}`,
      back: HOME,
      right: "",
      acts: '<div class="ht" style="height:64px;width:100%"></div><div class="ht" style="height:50px;flex:1;border-radius:14px"></div><div class="ht" style="height:50px;flex:1.9;border-radius:14px"></div>',
    };
  const made = a.changes || [], tall = wide ? 200 : 130;
  switch (a.state) {
    case "missing":
      return { art: series([0, 1, 2].map(() => ["sign", GHOST, { thin: 0.5 }]), 130), title: "moi has no such question", sub: "It may be older than what moi keeps.", body: "", back: HOME, right: "" };
    case "applying": {
      const done = made.filter((c) => c.made).length;
      return {
        art: each(made, wide, wide ? 200 : 170, (i, c) => (c.made ? FULL[i % 3] : PROOF[i % 3])),
        title: done < made.length ? `Applying ${done + 1} of ${made.length}` : "Applied",
        sub: "You can close this. The chat is told when it ends.",
        body: list(made.map((c, i) => change(c, step(c.made ? "on" : i === done ? "run" : "")))),
        back: HOME,
        right: "",
      };
    }
    case "done":
      return {
        art: each(made, wide, wide ? 200 : 170, (i) => FULL[i % 3]),
        stamps: true,
        title: "Done",
        sub: `${esc(a.did)}: ${plural(made.length, "change", "changes")}, in ${a.took.toFixed(1)} s. ${esc(a.who)} was told.`,
        stamp: stamp("APPROVED", `${stamped(a.answered)} · MOI`, true),
        body: `${list(made.map((c) => change(c, step("on"), c.undo ? code(c.undo) : "")))}<p class="quiet small over">Undo any of them in Logs.</p>`,
        tab: "home",
      };
    case "failed":
      return {
        art: each(made, wide, wide ? 200 : 170, (i, c) => (c.made ? FULL[i % 3] : GHOST)),
        title: "It stopped half way",
        sub: esc(a.why_failed),
        body: `${list(made.map((c) => change(c, step(c.made ? "on" : c.failed ? "bad" : ""), c.made && c.undo ? code(c.undo) : "")))}<p class="quiet small over">${esc(a.who)} was told. What was made can be undone in Logs.</p>`,
        tab: "home",
      };
    case "denied":
      return {
        art: each(made, wide, wide ? 200 : 170, () => GHOST, () => ({ thin: 0.35 })),
        stamps: true,
        title: "Nothing changed",
        sub: `${esc(a.who)} was told${a.reason ? ", with your reason:" : "."}`,
        stamp: stamp("DENIED", stamped(a.answered), false),
        body: a.reason ? card(`<span class="quote">${esc(a.reason)}</span>`, "said") : "",
        tab: "home",
      };
    case "expired":
      return {
        art: each(made, wide, tall, () => GHOST, (i) => ({ thin: [0.25, 0.5, 0.72][i % 3] })),
        title: "This one ran out",
        sub: `Nobody answered within ${span(a.lasts).replace("1 h", "an hour")}, so nothing changed. ${esc(a.who)} was told, and can ask again.`,
        body: `${left(0, "0 min left", `ended at ${clock(a.until)}`, wide ? 64 : 40)}${h2("What it wanted")}<div class="faded">${list(made.map((c) => change(c, step())))}</div>`,
        tab: "home",
      };
    case "ended":
      return { art: each(made, wide, tall, () => GHOST, () => ({ thin: 0.5 })), title: "This session has ended", sub: `${esc(a.who)} can no longer use moi, so there is nothing to answer.`, body: "", tab: "home" };
  }
  // it waits
  const moved = a.moved, live = made.filter((c) => !c.dropped), dropped = made.filter((c) => c.dropped);
  const deny = ui.denying === a.id, secret = a.secrets?.[0];
  if (deny && !wide)
    return {
      art: each(live, wide, tall, (i) => PROOF[i % 3]),
      title: named(a.asks),
      sub: about(a),
      body: `${h2("Say why, if you like")}<textarea class="field" rows="3" name="reason" aria-label="Your reason">${esc(ui.reason?.id === a.id ? ui.reason.says : "")}</textarea><p class="quiet over">${esc(a.who.split(",")[0])} is told, word for word.</p>`,
      back: [null, "Back", "undeny"],
      right: "",
      acts: button("Back", { b: 1, do: "undeny" }) + button("Deny it", { b: 1, k: 1, do: "deny", on: a.id }),
    };
  if (secret && !wide)
    return {
      art: one("envelope", "h", 190, { cell: 4.8, fit: 1.05 }),
      title: esc(secret.title),
      sub: `${esc(a.who)} is running <span class="mono">moi ${esc(a.command)}</span>, which needs one. ${esc(a.who.split(",")[0])} never sees it.`,
      body: `${a.secrets.map((s) => typed(s, `secret:${s.name}`)).join('<div class="gap"></div>')}<p class="quiet over">It goes straight into moi's secrets. moi tries it, then carries on: ${plural(live.length, "change", "changes")}${a.where ? `, ${esc(a.where)}` : ""}.</p>`,
      back: HOME,
      right: "",
      acts: button("Not now", { b: 1, do: "denying" }) + button("Save and approve", { b: 1, k: 1, do: "approve", on: a.id }),
    };
  const dots = wide ? 64 : 40;
  const plan = `${list(live.map((c) => change(c, step())))}${dropped.length ? `<div class="faded over-list">${list(dropped.map((c) => change({ ...c, what: c.what }, step("on")).replace(`<b>${named(c.what)}</b>`, `<b><s>${named(c.what)}</s></b>`)))}</div>` : ""}`;
  // it writes without asking already: there is nothing to give
  const open = a.window && D.mcp?.windows.find((w) => w.kind === "write" && w.name === a.who);
  const window = a.window && !open ? choice(["No", "1 h", "4 h", "12 h"], ui.choice.window || 0, "window") : "";
  const title = moved ? "The server changed, so here is the new plan" : named(a.asks), sub = moved ? esc(moved) : about(a);
  const approve = `${moved ? "Approve the new plan" : "Approve"}`;
  const art = each(made, wide, tall, (i, c) => (c.dropped ? GHOST : PROOF[i % 3]), (i, c) => (c.dropped ? { thin: 0.5 } : {}));
  const time = timeLeft(a.until, a.lasts, now, (t) => `${t} left to answer`, nothing, dots);
  if (wide)
    return {
      art,
      body: `<div class="ask"><div><h1>${title}</h1><p class="quiet sub">${sub}</p>${time}${wants(a, plan, moved)}${answered(a)}${a.root ? `<p class="quiet over">It runs as root on ${esc(a.where)}, for ${esc(a.limit)} at most.</p>` : `<p class="quiet over">The command: <span class="mono">moi ${esc(a.command)}</span></p>`}</div><div class="card why"><h2 class="first">Why it waits</h2><p class="quiet">${esc(capital(a.why))}.${undoable(a)}</p><div class="dash"></div>${secret ? `${a.secrets.map((s) => typed(s, `secret:${s.name}`)).join("")}<div class="dash"></div>` : ""}${window ? `<b class="then">And then let it write without asking?</b>${window}<p class="quiet small over">Root, secrets, an undo, an answer that is yours and data gone for good still ask.</p>` : ""}<textarea class="field reason" rows="2" name="reason" placeholder="Reason, if you deny (${esc(a.who.split(",")[0])} is told)" aria-label="Your reason, if you deny"></textarea><div class="pair">${button("Deny", { b: 1, do: "deny", on: a.id })}${button(approve, { b: 1, k: 1, do: "approve", on: a.id })}</div></div></div>`,
      back: HOME,
      right: "",
    };
  return {
    art,
    title,
    sub,
    body: `${time}${wants(a, plan, moved)}${answered(a)}${moved ? "" : `<p class="quiet over">${a.root ? `It is stopped after ${esc(a.limit)}. ` : ""}It waits because ${esc(a.why)}.${undoable(a)}</p>`}`,
    back: HOME,
    right: "",
    acts: `${window && !moved ? `<div class="after"><b>And then let it write without asking?</b>${window}</div>` : ""}${button("Deny", { b: 1, do: "denying" })}${button(approve, { b: 1, k: 1, do: "approve", on: a.id })}`,
  };
};

// ------------------------------------------------------------------ setting up a device
const steps = (n) => `<div class="steps" role="img" aria-label="Step ${n} of 3">${[1, 2, 3].map((i) => `<i class="${i <= n ? "on" : ""}"></i>`).join("")}</div>`;
const big = (n, v) => one(n, v, 300, { cell: 5.4, fit: 1 });
const number = (n) => `<b class="serif nb">${n}</b>`;
/** The pages with the lock and the keypad: gate.js draws them. */
export const signin = () => ({ gate: "signin", alone: true });
export const another = () => ({ gate: "another", alone: true });
const PASSKEY = '<svg class="pk-sign" viewBox="0 0 24 24" aria-hidden="true"><circle cx="9" cy="8" r="4"/><path d="M2.5 20c0-4 3-6 6.5-6 1.300 0 2.500.3 3.500.8"/><circle cx="17.500" cy="13" r="2.800"/><path d="M17.500 15.800V21l1.600-1.300M17.500 18l1.600-1"/></svg>';
/** After a passcode was chosen, once: a passkey beside it. */
export const offer = ({ wide }) => ({
  alone: true,
  right: "",
  middle: true,
  art: wide ? "" : series(["a", "b", "c", "d"].map((v) => ["key", v]), 98),
  body: `<div class="offer">${PASSKEY}<h1>Add a passkey?</h1><p class="quiet">Then Face ID or Touch ID opens moi here. Your passcode goes on working, on every device.</p><p class="tells" role="alert"></p></div>`,
  acts: `${button(`${icon("passkey")}Add a passkey`, { b: 1, k: 1, do: "offer:yes" })}${button("Not now", { b: 1, do: "offer:no" })}<p class="quiet small center">You can add one later, in Settings under Passcode.</p>`,
});
export const setup = ({ ui }) => {
  const s = ui.setup;
  const plain = { alone: true, logo: true, large: true };
  if (s.gone) return { ...plain, art: big("key", GHOST), title: "This link no longer works", sub: "It works once, for ten minutes. On the server, this makes a new one:", body: '<div class="field mono over">moi app passcode</div>' };
  if (s.step === 1)
    return {
      ...plain,
      art: big("phone", "d"),
      before: steps(1),
      title: "Put moi on your Home Screen",
      sub: "An iPhone lets only an app on the Home Screen ring.",
      body: list(row(number(1), "Tap Share", "in Safari's bar, the square with the arrow"), row(number(2), "Add to Home Screen", "then open moi from there")),
      acts: '<p class="quiet small center">This page goes on when moi is opened from the Home Screen.</p>',
    };
  if (s.step === 2) return { gate: "setup", alone: true };
  if (s.step === 3)
    return {
      ...plain,
      art: big("bell", "a"),
      before: steps(3),
      title: "Let it ring",
      sub: "When something goes down, and when Claude or ChatGPT needs your yes. moi sends one now to try it.",
      body: s.refused ? card(`<b>It didn't ring</b><p class="quiet small under">${esc(s.refused)}</p>`) : "",
      acts: `${button("Allow pushes and send a test", { b: 1, k: 1, do: "setup:ring" })}${ui.device === "iPhone" ? "" : '<p class="quiet small center"><button class="plain" data-do="setup:later">Not on this device</button></p>'}`,
    };
  return {
    art: series([["phone", "a"], ["key", "b"], ["bell", "c"]], 170),
    alone: true,
    logo: true,
    title: s.rang ? "It rang" : "You are in",
    sub: s.rang ? `This ${esc(ui.device)} is set up. E-mails go on as before.` : `This ${esc(ui.device)} is set up, and stays quiet.`,
    body: `${list(ui.standalone && row(step("on"), "On your Home Screen", "moi"), row(step("on"), "Your passcode", "it opens moi on every device"), s.key && row(step("on"), "A passkey", ui.verifier === "your passkey" ? "kept on this device" : ui.verifier), row(step(s.rang ? "on" : ""), "Pushes", s.rang ? `arrived in ${s.rang.toFixed(1)} s` : "off on this device"))}<div class="over wideish">${button("Open moi", { b: 1, k: 1, do: "setup:done" })}</div>`,
  };
};

// ------------------------------------------------------------------ a chat that wants to use moi
const LEVELS = [["read", "look", "loupe", "pa"], ["plan", "look and plan", "bulb", "pb"], ["write", "change things", "pencil", "d"], ["exec", "root", "match", "pa"]];
const PANEL = [["loupe", "pa", "h"], ["bulb", "pb", "b"], ["pencil", "pc", "g"], ["match", "pc", "a"]];
export const LEVEL_SAYS = ["It sees everything moi shows, secrets masked. It changes nothing.", "It can also plan any change, without making it.", "Sensitive writes still wait for you.", "It can run anything as root. On this server each command waits for you."];
export const adding = ({ ui, wide }) => {
  const g = ui.grant, on = g.level;
  const art = wide ? `<div class="four">${PANEL.map(([n, v, w], i) => print(n, i === on ? w : v, 400, { cell: 6, fit: 1.02 })).join("")}</div>` : series(PANEL.map(([n, v, w], i) => [n, i === on ? w : v]), 98);
  const levels = `<div class="levels" role="radiogroup" aria-label="What it may do">${LEVELS.map(([l, t, n, v], i) => `<button class="level${i === on ? " on" : ""}" role="radio" aria-checked="${i === on}" data-do="grant:level" data-on="${i}">${print(n, i === on ? "d" : v, 84, { cell: 3, fit: 1.05 })}<b>${l}</b><span class="quiet small">${t}</span></button>`).join("")}</div>`;
  const choose = (title, words, at, name) => `<div>${h2(title)}${choice(words, at, name)}</div>`;
  return {
    alone: true,
    split: wide,
    art,
    logo: true,
    title: `What may ${esc(g.app)} do?`,
    sub: "You can change or end this any time, on MCP.",
    body: `${levels}<p class="quiet small over">${LEVEL_SAYS[on]}</p>${choose("Until", g.days.map((d) => `${d} d`), g.until, "until")}${h2("Its name")}<input class="field" name="name" value="${esc(g.name)}" aria-label="Its name" autocomplete="off">${wide ? `<div class="pair low">${button("Cancel", { b: 1, do: "grant:no" })}${button("Allow it", { b: 1, k: 1, do: "grant:yes" })}</div>` : ""}`,
    acts: wide ? "" : button("Cancel", { b: 1, do: "grant:no" }) + button("Allow it", { b: 1, k: 1, do: "grant:yes" }),
  };
};
