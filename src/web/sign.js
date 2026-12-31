/* The demo's sign: a dot in the page's margin that a pill grows out of, and the list of the journeys, a page
   like the app's. All of it lies over the page, and nothing of the page knows of it.
   ARCHITECTURE.md § The app (The demo). */
import { $, after, calm, mv } from "./moves.js";
import { JOURNEYS } from "./journeys.js";
import { player } from "./player.js";
import { esc } from "./words.js";

/** The passcode that opens the demo: any six digits do, but these are the ones that are said. */
export const CODE = "402711";
const FOLD = "M20 4l-6 6M14 5v5h5M4 20l6-6M10 19v-5H5";
/** Whether a page asks for the passcode there is, and how many digits it wants: not where one is chosen. */
const asked = () => {
  const pad = [...document.querySelectorAll(".pad-keys")].filter((e) => e.getClientRects().length && !e.closest("[inert],.gate-out,[data-ask=fresh],[data-ask=again]")).at(-1);
  return pad ? pad.parentElement.querySelectorAll(".digits i").length : 0;
};

/** `store` keeps a word for this tab, `exit` leaves the demo. */
export const make = ({ store, exit }) => {
  let e = null, list = null, digits = 0, on = false;
  const folded = () => store("dot") === "1";
  const $e = (s) => e.querySelector(s);
  /** As it is now: a dot, the pill, or at the top of the screen with the code. */
  const stands = () => {
    if (!e) return;
    const small = !digits && folded();
    e.classList.toggle("folded", small);
    e.classList.toggle("tells-code", digits > 0);
    $e(".pill").inert = small;
    $e(".spot").inert = !small;
    $e(".code").textContent = digits ? `Passcode ${CODE.repeat(3).slice(0, digits)}` : "";
  };
  const folds = (is) => {
    store("dot", is ? "1" : "0");
    const inside = e?.contains(document.activeElement);
    stands();
    if (inside) $e(is ? ".spot" : ".lists").focus({ preventScroll: true });
  };
  const shows = () => {
    hides();
    e = document.createElement("div");
    // it grows out of the dot
    e.className = "demo-sign folded";
    e.dataset.over = "";
    e.setAttribute("role", "region");
    e.setAttribute("aria-label", "The demo");
    e.innerHTML = `<div class="pill"><span>Demo</span><b class="code"></b><button type="button" class="lists">Journeys</button><button type="button" class="exit">Exit</button><button type="button" class="fold" aria-label="Collapse" title="Collapse"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="${FOLD}"/></svg></button></div><button type="button" class="spot" aria-label="Open the demo's sign"></button>`;
    $e(".lists").addEventListener("click", lists);
    $e(".exit").addEventListener("click", exit);
    $e(".fold").addEventListener("click", () => folds(true));
    $e(".spot").addEventListener("click", () => folds(false));
    document.body.append(e);
    void e.offsetWidth;
    stands();
  };
  const hides = () => {
    e?.remove();
    e = null;
  };
  const starts = (j, part) => {
    shuts(true);
    hides();
    player.start(j, part);
  };
  const lists = () => {
    if (list) return;
    const was = JSON.parse(store("stopped") || "null");
    list = document.createElement("section");
    list.className = "demo-list";
    list.dataset.over = "";
    list.tabIndex = -1;
    list.setAttribute("aria-label", "Journeys");
    list.style.left = `${$("#stage").offsetLeft}px`;
    list.innerHTML = `<header><button type="button" class="shut">Close</button></header><div class="in"><h1>Journeys</h1><p class="quiet">All of moi, as you would come by it. They play by themselves. Touch the page, and it stands still.</p><button type="button" class="btn b k" data-j="0">Play all</button>${was ? `<button type="button" class="btn b" data-j="${was.journey}" data-part="${was.part}">Go on with ${was.journey + 1}, ${esc(JOURNEYS[was.journey].name)}</button>` : ""}<ol>${JOURNEYS.map((j, i) => `<li><button type="button" data-j="${i}"><b class="serif">${i + 1}</b><span><b class="serif">${esc(j.name)}</b><small>${esc(j.about)}</small></span></button></li>`).join("")}</ol></div>`;
    $(".shut", list).addEventListener("click", () => shuts());
    list.addEventListener("click", (x) => {
      const b = x.target.closest("[data-j]");
      if (b) starts(+b.dataset.j, +(b.dataset.part || 0));
    });
    document.body.append(list);
    mv(list, [{ opacity: 0, translate: "0 -22px" }, { opacity: 1, translate: "none" }], 260);
    // what it closes to
    folds(true);
    list.focus({ preventScroll: true });
  };
  const shuts = (now) => {
    const l = list;
    list = null;
    if (!l) return;
    if (l.contains(document.activeElement)) $e(".spot")?.focus({ preventScroll: true });
    mv(l, [{ opacity: 1 }, { opacity: 0, translate: "0 -14px" }], 160, 0, "ease-in", { fill: "forwards" });
    after(calm() || now ? 0 : 160, () => l.remove());
  };
  /** The first touch or letter on the page folds it, and does there what it was meant to do. */
  const touched = (x) => {
    if (!e || x.target.closest?.("[data-over]")) return;
    if (list) return shuts();
    if (!folded()) folds(true);
  };
  const typed = (x) => {
    if (!e || !x.isTrusted || x.metaKey || x.ctrlKey || x.altKey) return;
    if (x.key === "Escape") return list ? shuts() : folded() || folds(true);
    // Enter presses what the keyboard is on, as a finger does
    const presses = ["Enter", " "].includes(x.key) && x.target.matches?.("button,[role]") && !x.target.closest("[data-over]");
    if ((presses || (x.key.length === 1 && x.key !== " ")) && !list && !folded()) folds(true);
  };
  const looks = () => {
    const n = e ? asked() : 0;
    if (n === digits) return;
    digits = n;
    stands();
  };
  return {
    /** It is there from now on; `first`, the list with it. */
    shows: (first) => {
      if (!on) {
        on = true;
        addEventListener("pointerdown", touched, true);
        addEventListener("keydown", typed, true);
        new MutationObserver(looks).observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-ask", "inert"] });
      }
      digits = 0;
      shows();
      looks();
      if (first) lists();
    },
    hides: () => (shuts(true), hides()),
    opens: () => folds(false),
  };
};
