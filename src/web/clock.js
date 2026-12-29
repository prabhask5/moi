/* The demo's clock. It stands in the place of the browser's own while the demo is open: held, everything
   on the page stands still where it is, in the middle of a movement too, and goes on from there; skipped,
   what would have to be waited for is over at once, in the order in which it would have come. That is how a
   journey is taken to a part in the middle of it. ARCHITECTURE.md § The app (The demo). */

/** The browser's own, for what goes on while everything else stands still: the bar, the card of a jump. */
export const real = {
  now: performance.now.bind(performance),
  later: window.setTimeout.bind(window),
  never: window.clearTimeout.bind(window),
  frame: window.requestAnimationFrame.bind(window),
  unframe: window.cancelAnimationFrame.bind(window),
  date: Date.now.bind(Date),
};
let said = real.now(), since = said, rate = 1, held = null, skips = false, nth = 1e6, passed = 0;
const timers = new Map(), stopped = new Set();
let frames = new Map(), watches = 0, works = 0, waited = 0;

/** The time of the page. */
export const time = () => (held !== null ? held : skips ? said : said + (real.now() - since) * rate);
/** The same without what nobody sat through. */
export const watched = () => time() - passed;
const set = (to) => {
  said = to;
  since = real.now();
};
const fire = (id, t) => {
  if (t.every) t.due += t.every;
  else timers.delete(id);
  t.then(...t.more);
};
const arm = (id) => {
  const t = timers.get(id);
  if (!t || held !== null || skips) return;
  real.never(t.real);
  t.real = real.later(() => {
    if (!timers.has(id) || held !== null || skips) return;
    fire(id, t);
    if (t.every) arm(id);
  }, Math.max(0, (t.due - time()) / rate));
};
const armed = () => [...timers.keys()].forEach(arm);
/** What lies over the page is not the page's. */
const over = (a) => a.effect?.target?.closest?.("[data-over]") != null;
const animations = () => document.getAnimations().filter((a) => !over(a));
const freeze = () => {
  for (const a of animations())
    if (a.playState === "running") {
      a.pause();
      stopped.add(a);
    }
};
const framed = () => {
  const now = frames;
  frames = new Map();
  for (const f of now.values()) f(time());
};
/** Everything stands still, or goes on. */
export const hold = (on) => {
  if (on === (held !== null)) return;
  if (on) {
    held = time();
    for (const t of timers.values()) real.never(t.real);
    freeze();
    // what an answer that was on its way starts meanwhile stands still as well
    const look = () => {
      if (held === null) return;
      freeze();
      watches = real.later(look, 30);
    };
    return look();
  }
  real.never(watches);
  set(held);
  held = null;
  for (const a of stopped) if (a.playState === "paused") a.play();
  stopped.clear();
  armed();
  const late = frames;
  frames = new Map();
  for (const [id, f] of late) frame(f, id);
};
const frame = (f, id = ++nth) => {
  frames.set(id, f);
  if (held === null && !skips)
    real.frame(() => {
      if (held !== null || skips || !frames.delete(id)) return;
      f(time());
    });
  return id;
};
const breath = new MessageChannel();
const breathes = [];
let drawn = 0;
breath.port1.onmessage = () => breathes.shift()?.();
/** What is waiting for nothing but the browser gets its turn. */
export const turn = () =>
  new Promise((ok) => {
    breathes.push(ok);
    breath.port2.postMessage(0);
  });
/** What follows from the last thing gets its turn, and the browser too, but not after each: it would draw the page
 * every time, which nobody sees. */
const settles = async () => {
  for (let i = 0; i < 12; i++) await null;
  if (real.now() - drawn < 40) return;
  await turn();
  drawn = real.now();
};
/** Go on without waiting, for as long as `goes` says so: what is due next happens now. */
export const skip = async (goes) => {
  const from = time();
  hold(false);
  set(from);
  skips = true;
  for (const t of timers.values()) real.never(t.real);
  try {
    for (let idle = null; goes(); ) {
      await settles();
      let next = null, rests = waited > 0;
      for (const [id, t] of timers) {
        rests ||= !!t.rests;
        if (!next || t.due < next[1].due) next = [id, t];
      }
      // the hand waits for no time: something is really fetched or worked out, and the page's clock would run away
      if (!next || !rests || works) {
        idle ??= real.now();
        if (!next || real.now() - idle < (works ? 5000 : 40)) {
          await new Promise((ok) => real.later(ok, 1));
          continue;
        }
      } else idle = null;
      if (next[1].due > said) {
        // a frame at least between two moments that are further apart than one
        const far = next[1].due - said > 16;
        if (far) framed();
        said = Math.max(said, next[1].due);
        if (far)
          for (const a of animations()) {
            if (a.effect?.getComputedTiming().endTime === Infinity) continue;
            // whoever waits for its end is told now: the browser would do it with the next frame
            const ends = a.onfinish;
            a.onfinish = null;
            a.finish();
            ends?.call(a);
          }
      }
      fire(...next);
    }
  } finally {
    framed();
    skips = false;
    passed += said - from;
    set(said);
    armed();
    const late = frames;
    frames = new Map();
    for (const [id, f] of late) frame(f, id);
  }
};
export const isSkipping = () => skips;
/** How fast time goes: a test has none to lose. */
export const pace = (to) => {
  set(time());
  rate = to;
  armed();
  for (const a of animations()) a.updatePlaybackRate(to);
};
/** Wait so long, as somebody who watches would: on a jump this is what time goes on by. */
export const rests = (ms) => new Promise((ok) => (timers.get(wait(ok, ms, [])).rests = true));
/** The same for something of the page's that takes its time, as opening a page does. */
export const goesOn = (what) => {
  waited++;
  return Promise.resolve(what).finally(() => waited--);
};
/** Something is really fetched or worked out: no time goes by on a jump until it is there. */
export const fetches = async (what) => {
  works++;
  try {
    return await what;
  } finally {
    // (whoever waits for it is told first)
    turn().then(turn).then(() => works--);
  }
};
const sheds = (id) => {
  const t = timers.get(id);
  if (t) real.never(t.real);
  timers.delete(id);
};
const wait = (then, ms, more, every) => {
  const id = ++nth;
  timers.set(id, { then: typeof then === "function" ? then : () => {}, due: time() + Math.max(0, +ms || 0), every: every && Math.max(4, +ms || 0), more, real: 0 });
  arm(id);
  return id;
};
/** Puts this clock in the place of the browser's. */
export const wind = () => {
  Object.assign(window, {
    setTimeout: (then, ms, ...more) => wait(then, ms, more),
    setInterval: (then, ms, ...more) => wait(then, ms, more, true),
    clearTimeout: sheds,
    clearInterval: sheds,
    requestAnimationFrame: (f) => frame(f),
    cancelAnimationFrame: (id) => frames.delete(id),
  });
  performance.now = time;
  const from = real.date() - time();
  Date.now = () => from + time();
  // a passcode is worked out quickly here: nothing is kept that anybody could want
  const derive = crypto.subtle?.deriveBits.bind(crypto.subtle);
  if (derive) crypto.subtle.deriveBits = (how, ...more) => fetches(derive({ ...how, iterations: 1000 }, ...more));
  for (const [of, name] of [[window, "fetch"], [HTMLImageElement.prototype, "decode"]]) {
    const does = of[name];
    of[name] = function (...a) {
      return fetches(does.apply(this, a));
    };
  }
  // the page before comes when the browser says so
  const back = history.back.bind(history);
  history.back = () => {
    fetches(new Promise((ok) => (addEventListener("popstate", ok, { once: true }), real.later(ok, 1000))));
    back();
  };
  const animate = Element.prototype.animate;
  Element.prototype.animate = function (...a) {
    const it = animate.apply(this, a);
    if (rate !== 1 && !over(it)) it.updatePlaybackRate(rate);
    return it;
  };
};
