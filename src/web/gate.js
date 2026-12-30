/* Who gets in: the page with the lock, choosing a passcode, the offer of a passkey, the lock of this device,
   and the window a risky action asks in. ARCHITECTURE.md § The app (Getting in).
   All of them ask on one keypad (passcode.js); only who checks what was typed is different. */
import { LEAST, Lock, MOST, Pad, matches, verifier, waitAfter } from "./passcode.js";
import { $, $$, OUT, after, calm, mv, pause } from "./moves.js";
import { button, icon } from "./parts.js";

/** How soon the lock asks again, in seconds: the choices, and their words. */
export const SOON = [[0, "At once"], [60, "One minute"], [300, "Five minutes"], [3600, "One hour"]];

/** `app` is the page's own: `ui`, `source`, `data()`, what this device keeps (`kept`, `keep`), `sheet` and `shut`. */
export const make = (app) => {
  const { ui, source, data, kept, keep, sheet, shut } = app;
  // ---------------------------------------------------------------- what this device keeps
  const mine = () => {
    try {
      return JSON.parse(kept("lock")) || {};
    } catch {
      return {};
    }
  };
  const mind = (o) => keep("lock", JSON.stringify({ ...mine(), ...o }));
  /** It was right: from now on this device knows it too. */
  const knows = async (typed) => mind({ digits: typed.length, verifier: await verifier(typed), mark: null, wrong: 0, until: 0 });
  /** The server's state came: another passcode than the one this device knows makes it ask the server again. */
  const learns = (p) => {
    const m = mine();
    if (!p) return;
    if (m.verifier && m.mark == null) mind({ mark: p.mark });
    else if (m.verifier && m.mark !== p.mark) mind({ verifier: null, digits: p.digits, mark: p.mark });
    else if (m.digits !== p.digits) mind({ digits: p.digits });
  };
  const failed = (message, more) => Object.assign(new Error(message), more);
  /** What the server said of a passcode, as the keypad shows it. */
  const says = (e) => {
    if (e.code === "wrong_passcode") throw failed("Not that one.");
    if (e.until) throw failed("", { until: e.until });
    throw e;
  };
  const digits = () => data()?.settings.passcode?.digits || ui.there?.passcode?.digits || mine().digits || LEAST;
  const until = () => {
    const t = ui.there?.passcode?.wait_until;
    return t ? t * 1000 - source.now() + Date.now() : 0;
  };
  /** A passkey of this address, asked for by its button. Safari lets a page ask only a moment after the tap: where
   * getting ready took too long, the next tap asks at once. */
  const byKey = (purpose, then) => {
    let ready = null;
    return async (pad) => {
      const use = ready || (await source.prove(purpose));
      ready = null;
      let proof;
      try {
        proof = await use();
      } catch (e) {
        if (!e.late) throw e;
        ready = use;
        throw failed("Once more, please.");
      }
      return then(proof, pad);
    };
  };

  // ---------------------------------------------------------------- the page with the lock
  const face = (el, wide) => {
    el.innerHTML = '<div class="gate-art"><canvas class="lockprint" aria-hidden="true"></canvas></div><div class="gate-pad"></div>';
    el.classList.add("gate");
    el.classList.toggle("wide", wide);
    return new Lock($(".lockprint", el));
  };
  /** Right: the shackle springs up, the coloured half goes like a shutter, and the page is behind it. */
  const opens = async (el, lock, then) => {
    await Promise.all([lock.opens(), pause(calm() ? 0 : 640)]);
    const at = (await then()) || el, wide = at.classList.contains("wide");
    if (!calm() && at.isConnected) {
      mv($(".gate-art", at), [{ transform: "none" }, { transform: wide ? "translateX(-102%)" : "translateY(-102%)" }], 420, 0, "cubic-bezier(.6,0,.3,1)", { fill: "forwards" });
      mv($(".gate-pad", at), [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateY(24px)" }], 260, 0, "ease-in", { fill: "forwards" });
    }
  };
  /** Before anybody is signed in here. */
  const signin = (el, wide) => {
    const lock = face(el, wide), box = $(".gate-pad", el), there = ui.there || {};
    // the page behind comes by itself; what stands here plays out over it
    const inside = async () => {
      const over = document.createElement("section");
      over.className = "gate-out gate";
      over.classList.toggle("wide", wide);
      over.append(...el.childNodes);
      document.body.append(over);
      await app.start(new URLSearchParams(location.search).get("then") || "/", { still: true });
      after(calm() ? 0 : 430, () => over.remove());
      return over;
    };
    const right = async (typed) => {
      if (typed) await knows(typed);
      await opens(el, lock, inside);
    };
    const passkey = there.passkeys && window.PublicKeyCredential && byKey("signin", async (proof) => (await source.signin(proof), right()));
    if (!there.passcode) {
      box.innerHTML = passkey ? `<button class="btn b k use">${icon("passkey")}Use a passkey</button><p class="tells" role="alert"></p>` : '<h1>Nobody has a passcode yet</h1><p class="quiet pad-line">On the server, this makes a link where you choose one:</p><div class="field mono command">moi app passcode</div>';
      const b = $("button", box);
      b?.addEventListener("click", async () => {
        if (b.hasAttribute("aria-busy")) return;
        b.setAttribute("aria-busy", "true");
        await passkey().catch((e) => e.closed || ($(".tells", box).textContent = e.message));
        b.removeAttribute("aria-busy");
      });
      return { close: () => lock.close() };
    }
    const pad = new Pad(box, { digits: digits(), lock, until: until(), passkey, done: (typed) => source.signin({ passcode: typed }).then(() => right(typed), says) });
    return pad;
  };

  // ---------------------------------------------------------------- choosing one
  /** A new passcode, and that one once more; before them the one there is, where `now`. */
  const choose = (box, { lock, now, words, chosen, not }) => {
    let ask = (box.dataset.ask = now ? "now" : "fresh"), was = "", fresh = "", long = LEAST;
    const turn = async (next, said) => {
      ask = box.dataset.ask = next;
      pad.set("");
      if (next === "fresh") long = LEAST;
      const parts = [$("h1", box), $(".pad-line", box), $(".digits", box)];
      parts.forEach((e, i) => mv(e, [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(-18px)" }], 150, i * 20, "ease-in", { fill: "forwards" }));
      await pause(calm() ? 0 : 190);
      parts[0].textContent = words[next][0];
      parts[1].textContent = words[next][1];
      pad.many(next === "now" ? digits() : long);
      pad.word(extra());
      parts.forEach((e, i) => (e.getAnimations().forEach((a) => a.cancel()), mv(e, [{ opacity: 0, transform: "translateX(18px)" }, { opacity: 1, transform: "none" }], 300, i * 40)));
      pad.say(said || "");
      return "on";
    };
    const extra = () =>
      ask === "fresh" ? ["Longer", (p) => {
        if (long >= MOST) return;
        p.many(++long);
        mv(p.dots.lastChild, [{ scale: "0" }, { scale: "1" }], 260);
      }, "Longer: one more digit"] : null;
    const pad = new Pad(box, {
      digits: ask === "now" ? digits() : LEAST, lock, title: words[ask][0], line: words[ask][1], spare: extra(), below: not,
      done: async (typed) => {
        if (ask === "now") {
          await source.right(typed).catch(says);
          was = typed;
          return turn("fresh");
        }
        if (ask === "fresh") {
          fresh = typed;
          return turn("again");
        }
        if (typed !== fresh) {
          await pad.wrong("That was another one. From the start.");
          return turn("fresh", "That was another one. From the start.");
        }
        try {
          await chosen(typed, was);
        } catch (e) {
          if (!now || e.code !== "wrong_passcode") throw e;
          return turn("now", "Not that one.");
        }
        await knows(typed);
      },
    });
    return pad;
  };
  const WORDS = {
    now: ["Your passcode now", "Then you choose another one."],
    fresh: ["Choose a passcode", "Six digits, or more. It opens moi on every device."],
    again: ["Once more", "So that it is the one you meant."],
  };
  /** On the page of the server's link: `then` once it is chosen, and this device is signed in. */
  const first = (el, code, wide, then) => {
    const lock = face(el, wide);
    return choose($(".gate-pad", el), { lock, words: WORDS, chosen: (typed) => source.setup(code, typed).then(() => lock.opens()).then(() => then(typed)) });
  };
  /** In Settings, and once for whoever has only a passkey. */
  const another = (el, wide, { proof, then, not }) => {
    const lock = face(el, wide), has = !!data()?.settings.passcode;
    return choose($(".gate-pad", el), {
      lock, now: has, not, words: { ...WORDS, fresh: [has ? "The new one" : WORDS.fresh[0], WORDS.fresh[1]] },
      chosen: async (typed, was) => {
        await source.passcode(typed, proof ? await proof() : { passcode: was });
        await lock.opens();
        then();
      },
    });
  };

  // ---------------------------------------------------------------- a risky action asks
  /** The window: `title` and `line` say what happens, the last digit is the yes. `run(proof)` does it, and what it
   * gives is the answer; a wrong passcode asks again in the same window. */
  const asks = ({ title, line, purpose, run, stay = "Stay", meanwhile }) =>
    new Promise((ok, no) => {
      const w = sheet('<div class="sb asks"></div>'), box = $(".asks", w), there = ui.there || {};
      $(".sheet", w).setAttribute("aria-label", title.replace(/&[a-z#0-9]+;/g, " "));
      let pad = null;
      const ends = (then, x) => {
        w.onshut = null;
        shut(w);
        then(x);
      };
      w.onshut = () => {
        pad?.close();
        no(failed("closed", { closed: true }));
      };
      const does = async (proof) => {
        const r = await run(proof).catch((e) => {
          if (["wrong_passcode", "wait"].includes(e.code)) return says(e);
          ends(no, e);
          pad?.close();
          return "over";
        });
        if (r === "over") return;
        await pause(calm() ? 0 : 160);
        pad?.close();
        ends(ok, r);
      };
      const passkey = (data() && !ui.stopped ? data().settings.passkeys.length > 0 : there.passkeys) && window.PublicKeyCredential && byKey(purpose, does);
      // where moi has stopped nobody can check a passcode; Terminal checks a passkey by itself
      if (!ui.stopped && (data()?.settings.passcode || there.passcode)) {
        pad = new Pad(box, { digits: digits(), title, line, meanwhile, spare: [stay, () => shut(w)], passkey, done: async (typed) => {
          await does({ passcode: typed });
          knows(typed);
        } });
        $("h1", box).outerHTML = `<h2>${title}</h2>`;
        return;
      }
      box.innerHTML = `<h2>${title}</h2><p class="quiet">${line}</p><p class="tells" role="alert"></p>${passkey ? "" : `<p class="quiet">${ui.stopped ? "moi checks your passcode, and it has stopped. At home, ssh still leads in." : "Choose a passcode first, in Settings."}</p>`}<div class="two">${button(stay, { b: 1, do: "shut" })}${passkey ? button(`${icon("passkey")}Use a passkey`, { b: 1, k: 1 }) : ""}</div>`;
      const b = $(".btn.k", box);
      b?.addEventListener("click", async (e) => {
        e.stopPropagation();
        if (b.hasAttribute("aria-busy")) return;
        b.setAttribute("aria-busy", "true");
        await passkey().catch((x) => x.closed || ($(".tells", box).textContent = x.message));
        b.removeAttribute("aria-busy");
      });
    });

  // ---------------------------------------------------------------- the lock of this device
  let locked = null;
  const soon = () => mine().after ?? null;
  /** Out of sight for longer than it may be: it is locked, before anything of it is seen. */
  const due = () => {
    const wait = soon();
    if (wait === null) return false;
    const seen = +kept("seen") || 0;
    return !seen || Date.now() - seen >= wait * 1000;
  };
  const stamp = () => locked || soon() === null || keep("seen", String(Date.now()));
  /** Lock it: the keypad over everything. It opens with what this device knows, so with no signal too. */
  const lock = () => {
    if (locked) return locked.open;
    const el = document.createElement("section"), wide = app.wide(), was = document.activeElement;
    el.className = "view gate locked";
    const behind = [$("#stage"), $("#rail")];
    behind.forEach((e) => (e.inert = true));
    document.body.append(el);
    const art = face(el, wide), m = mine();
    let done;
    locked = { el, open: new Promise((ok) => (done = ok)) };
    const right = async () => {
      mind({ wrong: 0, until: 0 });
      locked = null;
      stamp();
      await opens(el, art, async () => behind.forEach((e) => (e.inert = false)));
      pad.close();
      after(calm() ? 0 : 430, () => el.remove());
      was?.focus?.({ preventScroll: true });
      done();
    };
    const wrong = () => {
      const n = (mine().wrong || 0) + 1, wait = waitAfter(n);
      mind({ wrong: n, until: wait ? Date.now() + wait : 0 });
      throw failed("Not that one.", wait ? { until: Date.now() + wait } : {});
    };
    const passkey = ui.there?.passkeys && navigator.onLine && byKey("signin", async (proof) => (await source.signin(proof), right()));
    const pad = new Pad($(".gate-pad", el), {
      digits: m.digits || digits(), lock: art, until: m.until, passkey,
      done: async (typed) => {
        const k = mine();
        if (k.verifier && (await matches(typed, k.verifier))) return right();
        // it may be another one since: only the server knows
        try {
          await source.signin({ passcode: typed });
        } catch (e) {
          if (e.away || e.stopped) return k.verifier ? wrong() : Promise.reject(failed("No signal. The new passcode is checked by your server."));
          return says(e);
        }
        await knows(typed);
        await right();
      },
    });
    return locked.open;
  };
  /** Ask after so many seconds out of sight, or never with null. This device has to know the passcode for it. */
  const lockAfter = async (s) => {
    if (s !== null && !mine().verifier) await asks({ title: "Lock moi on this device?", line: "Your passcode, so that this device knows it with no signal too.", purpose: "signin", run: (proof) => source.signin(proof), stay: "Not now" });
    mind({ after: s });
    stamp();
  };
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) return stamp();
    if (due()) lock();
  });
  addEventListener("pagehide", stamp);
  setInterval(() => document.hidden || stamp(), 15000);
  return { signin, first, another, asks, lock, due, soon, lockAfter, learns, isLocked: () => !!locked };
};
