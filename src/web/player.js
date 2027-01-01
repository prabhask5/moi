/* Plays the journeys. A journey is a list of moments that are done one after another, each by the hand and on
   the page there is. To get to a part in the middle, everything before it is really done, at once and under a
   card with the part's name; going back is the same, from the beginning. ARCHITECTURE.md § The app (The demo). */
import { goesOn, hold, pace, real, skip, time, watched } from "./clock.js";
import * as hand from "./hand.js";
import { lay } from "./bar.js";
import { esc } from "./words.js";
import { JOURNEYS } from "./journeys.js";
import { LENGTHS } from "./lengths.js";

/** Long enough to read it, before anything happens, and how long it is looked at afterwards. */
const reading = (words) => Math.min(2600, 600 + words.length * 24);
const HOLD = 1700, EARLY = 3000;
/** The card of a part, and of a journey, lies there for so long at least; it comes and goes in FADE. */
const PART = 650, JOURNEY = 1900, FADE = 220;
const really = (ms) => new Promise((ok) => real.later(ok, ms));

let stage = null, over = null, sees = null, skipping = null, now = null, bar = null, pane = null, card = null, turn = 0, began = 0, goal = null, parts = [], lengths = [], ended = null;
/** What a test looks at: what could not be done, how long each moment took, and each jump; and `looks`, which is
 * asked at the end of each moment, while everything stands still. */
export const told = { missed: [], took: {}, jumps: [], over: 0, speed: 1, looks: null };

/** Whether it is played on this size. */
const here = (m, wide) => !(wide ? m.phone : m.wide);
const cut = (j) => {
  const { name, moments } = JOURNEYS[j], wide = hand.isWide();
  parts = [];
  moments.forEach((m, i) => {
    if (m.part) parts.push({ name: m.part, moments: [] });
    if (here(m, wide)) parts.at(-1).moments.push(i);
  });
  parts = parts.filter((p) => p.moments.length);
  const known = LENGTHS[wide ? "computer" : "phone"]?.[name];
  lengths = moments.map((m, i) => (!here(m, wide) ? 0 : known?.[i] || reading(m.says) + 1800 + (m.hold ?? HOLD)));
};
const before = (m) => lengths.slice(0, m).reduce((a, b) => a + b, 0);
const partOf = (m) => {
  const next = parts.findIndex((p) => p.moments[0] > m);
  return (next < 0 ? parts.length : Math.max(1, next)) - 1;
};
const spent = () => (now?.going ? 0 : watched() - began);
const at = () => Math.min(goal ?? now?.moment ?? 0, lengths.length - 1);

export const player = {
  now: () => now,
  parts: () => parts,
  part: () => partOf(at()),
  says: () => JOURNEYS[now.journey].moments[at()].says,
  /** Where each part ends, and how far it is, from 0 to 1. */
  ends: () => parts.map((_, i) => before(parts[i + 1]?.moments[0] ?? lengths.length) / before(lengths.length)),
  far: () => (now ? (before(at()) + Math.min(spent(), lengths[at()])) / before(lengths.length) : 0),
  into: () => before(at()) - before(parts[player.part()].moments[0]) + spent(),
  /** Whether going back goes to the one before, and does not begin this one again. */
  early: (what) => (what === "part" || player.part() === 0) && player.into() < EARLY,
  last: () => now.journey + 1 >= JOURNEYS.length,
  start: (j, part = 0) => {
    cut(j);
    return begin(j, parts[part]?.moments[0] ?? 0);
  },
  go: (part) => {
    const to = parts[part]?.moments[0];
    if (!now || to === undefined) return;
    if (now.going || to <= now.moment) return void begin(now.journey, to);
    // it is further on: what is between is done from here
    goal = to;
    jumped = real.now();
    shows(now.journey, to);
    says({ going: true, held: false });
    hold(false);
    const mine = turn;
    really(FADE).then(() => {
      if (mine === turn && goal !== null) skipping = rush(mine);
    });
  },
  back: (what) => {
    if (!now) return;
    const by = player.early(what) ? 1 : 0;
    if (what === "part") player.go(Math.max(0, player.part() - by));
    else player.start(Math.max(0, now.journey - by));
  },
  on: (what) => {
    if (!now) return;
    if (what === "part") player.go(Math.min(parts.length - 1, player.part() + 1));
    else if (!player.last()) player.start(now.journey + 1);
  },
  /** Everything stands still, or goes on. */
  stand: (is) => {
    if (!now) return;
    if (!now.going) hold(is);
    says({ held: is });
  },
  stop: () => {
    const left = now && { journey: now.journey, part: player.part() };
    end();
    ended?.(left);
  },
};
/** On the way to its goal nothing is waited for, and nothing is drawn: a card lies over it. */
const rush = async (mine) => {
  sees(false);
  await skip(() => mine === turn && goal !== null);
  if (mine === turn) sees(true);
};
let jumped = 0;
const says = (change) => {
  now = { ...now, ...change };
  bar?.says();
  pane?.classList.toggle("on", !!now.held);
  pane?.setAttribute("aria-label", now.held ? "Go on, on the page" : "Stand still, on the page");
};
const shows = (j, to) => {
  if (!card) {
    card = document.createElement("div");
    card.className = "jump";
    card.dataset.over = "";
    document.body.append(card);
    void card.offsetWidth;
  }
  const { name, about } = JOURNEYS[j], p = partOf(to), [title, line, more] = to ? [parts[p].name, `Part ${p + 1} of ${parts.length}`, name] : [name, `${j + 1} of ${JOURNEYS.length}`, about];
  card.innerHTML = `<div><h1>${esc(title)}</h1><hr><p>${line}<br>${esc(more)}</p></div>`;
  card.classList.add("on");
};
const uncards = () => {
  const c = card;
  card = null;
  c?.classList.remove("on");
  real.later(() => c?.remove(), FADE + 40);
};

/** Opens a journey: its card comes over the page, and the app is begun anew under it. */
const begin = async (j, to) => {
  const mine = ++turn, mineStill = () => mine === turn, asked = real.now(), J = JOURNEYS[j];
  hold(false);
  hand.end();
  jumped = asked;
  cut(j);
  // its first moment on this screen: the one before may be a phone's, or a computer's
  const first = parts[0].moments[0], from = to > first ? to : 0;
  goal = from;
  if (!now) dress(j);
  shows(j, from);
  says({ journey: j, moment: first, going: true, held: false });
  await really(FADE);
  if (!mineStill()) return;
  hand.begin();
  skipping = rush(mine);
  try {
    await goesOn(stage(J));
  } catch (e) {
    told.missed.push(`${J.name}, its beginning: ${e.message}`);
  }
  const { moments } = J, wide = hand.isWide(), theirs = over(mineStill), h = { ...hand, ...theirs };
  for (const [k, does] of Object.entries(theirs)) if (does?.constructor?.name === "AsyncFunction") h[k] = (...a) => goesOn(does(...a));
  if (!mineStill()) return;
  /** It is where it was going: the card goes away, and it goes on from here as it is meant. */
  const arrive = async (m) => {
    await hand.settled();
    if (!mineStill()) return;
    const isPart = goal > 0;
    goal = null;
    await skipping;
    told.jumps.push({ journey: j, to: m, ms: Math.round(real.now() - jumped) });
    began = watched();
    await really(Math.max(0, (isPart ? PART : JOURNEY) / told.speed - (real.now() - jumped)));
    if (!mineStill()) return;
    uncards();
    began = watched();
    says({ moment: m, going: false });
    if (now.held) hold(true);
    if (!J.opens || m) await hand.rest(FADE);
  };
  const took = (told.took[J.name] = told.took[J.name] || []);
  for (let i = 0; i < moments.length; i++) {
    const m = moments[i];
    if (!here(m, wide)) continue;
    if (goal !== null && i >= goal) await arrive(i);
    if (!mineStill()) return;
    if (goal === null) began = watched();
    const from = time();
    says({ moment: i });
    await hand.rest(reading(m.says));
    if (!mineStill()) return;
    // what happens at the top of a phone is seen: the bar steps aside once its words are read
    const aside = m.aside && !wide;
    if (aside) bar?.aside(true);
    try {
      await m.does?.(h);
    } catch (e) {
      if (!mineStill()) return;
      told.missed.push(`${J.name}, "${m.says}": ${e.message}`);
    }
    if (!mineStill()) return;
    hand.lift();
    await hand.settled();
    await hand.rest(m.hold ?? HOLD);
    if (!mineStill()) return;
    if (aside) bar?.aside(false);
    took[i] = Math.round(time() - from);
    if (goal !== null) continue;
    if (told.looks) {
      hold(true);
      await told.looks(J.name, i);
      hold(false);
    }
  }
  told.over++;
  if (goal !== null) {
    goal = null;
    await skipping;
    return end();
  }
  if (j + 1 < JOURNEYS.length) return begin(j + 1, 0);
  end();
  ended?.(null, true);
};
/** All of a journey, without waiting for any of it. */
export const through = (j) => {
  cut(j);
  return begin(j, 1e9);
};
/** How fast it all goes, for a test. */
export const speed = (to) => {
  told.speed = to;
  pace(to);
};
const dress = (j) => {
  pane = document.createElement("button");
  pane.type = "button";
  pane.className = "pane";
  pane.dataset.over = "";
  pane.tabIndex = -1;
  pane.innerHTML = "<span>Touch to go on</span>";
  pane.addEventListener("click", () => player.stand(!now.held));
  document.body.append(pane);
  now = { journey: j, moment: 0, held: false, going: true };
  bar = lay(player);
  document.documentElement.classList.add("plays");
};
const end = () => {
  turn++;
  goal = null;
  sees(true);
  hold(false);
  hand.end();
  uncards();
  bar?.off();
  pane?.remove();
  bar = pane = now = null;
  document.documentElement.classList.remove("plays");
};
// what is typed meanwhile is not for the app: the space bar is a touch, and nothing else is anything
addEventListener("keydown", (e) => {
  if (!now || !e.isTrusted || e.metaKey || e.ctrlKey || e.altKey || e.key === "Tab" || e.target.closest?.(".journey")) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === " " && !e.repeat) player.stand(!now.held);
}, true);
/** `sets` begins a journey's server and page, `does` gives what the hand can't do, `ends` says that it is over, and
 * `looks` whether anybody sees the page. */
export const using = (sets, does, ends, looks) => {
  sees = looks;
  stage = sets;
  over = does;
  ended = ends;
};

// A phone on its side asks to be turned, and nothing is seen of the journey: it waits. (It would not find its way
// either: a large one is laid out as a computer then.)
const side = matchMedia("(orientation: landscape) and (min-width: 540px) and (max-height: 500px) and (pointer: coarse)");
let waits = false;
side.addEventListener("change", () => {
  if (side.matches ? !now || now.held : !waits) return;
  waits = side.matches;
  player.stand(waits);
});
