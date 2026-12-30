/* A page that is drawn again changes in place: only what differs, each thing found by its key
   (data-k), so what the user typed stays and every change plays as what it is: inks go down or lift,
   a row leaves and the others close up, a dot pops. ARCHITECTURE.md § The app (Motion). */
import { put, OUT, SPRING, beats, calm, gone, mv, pops, puff, rows, titles, touch, turn, $$ } from "./moves.js";
import { rest, shows } from "./dots.js";

const keyOf = (n) => (n.nodeType !== 1 ? "#" : n.dataset.k ? `=${n.dataset.k}` : `${n.nodeName}.${n.classList[0] || ""}`);
const keyed = (root) => $$(".list>[data-k],.grid>[data-k],.hubs>[data-k],.series>[data-k]", root).filter((e) => !e.leaving);
/** Where every keyed thing stands; call the answer once they may have moved, and they slide there. */
const places = (root) => {
  if (calm()) return () => {};
  const were = new Map(keyed(root).map((e) => [e, e.getBoundingClientRect()]));
  return (ms = 380) => {
    for (const [e, a] of were) {
      if (!e.isConnected || e.leaving) continue;
      const b = e.getBoundingClientRect(), x = a.left - b.left, y = a.top - b.top;
      if (Math.abs(x) + Math.abs(y) > 1 && b.top < innerHeight + 200) mv(e, [{ transform: `translate(${x}px,${y}px)` }, { transform: "none" }], ms, 0, SPRING);
    }
  };
};
const leave = (el, root) => {
  let over = false;
  const end = () => {
    if (over) return;
    over = true;
    const slide = places(root), row = el.parentElement;
    el.remove();
    // a row of prints keeps its places until the one that goes has gone
    if (row?.matches(".series") && ![...row.children].some((x) => x.leaving) && row.dataset.n) row.style.setProperty("--n", row.dataset.n);
    slide();
  };
  el.style.pointerEvents = "none";
  // a movement that something else cut short never says that it has ended
  setTimeout(end, 1000);
  if (el.matches("canvas[data-p]")) return gone(el, [0.5, 1], end);
  const a = mv(el, [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(-14px)" }], 240, 0, "ease-in", { fill: "forwards" });
  if (a) a.onfinish = end;
  else end();
};
/** The attributes a movement or the user's hand keeps. */
const KEPT = new Set(["data-p", "value", "width", "height", "aria-busy"]);
const attributes = (el, to) => {
  for (const { name } of [...el.attributes]) if (!to.hasAttribute(name) && !KEPT.has(name)) el.removeAttribute(name);
  for (const { name, value } of to.attributes) if (!KEPT.has(name) && el.getAttribute(name) !== value) el.setAttribute(name, value);
};
const element = (el, to, cx) => {
  if (el.nodeName === "CANVAS" && to.dataset.p) {
    const was = shows(el), is = JSON.parse(to.dataset.p);
    attributes(el, to);
    if (was.touched === undefined && JSON.stringify(was) !== JSON.stringify(is)) {
      el.dataset.p = to.dataset.p;
      cx.turned.push([el, was]);
    }
    return;
  }
  const state = el.className, own = el.dataset.own !== undefined && to.dataset.own !== undefined;
  const grew = el.nodeName === "circle" && el.closest(".left") && +to.getAttribute("r") > +el.getAttribute("r") + 1;
  const across = el.matches(".series") && to.style.getPropertyValue("--n"), was = across && el.style.getPropertyValue("--n");
  attributes(el, to);
  if (own) return;
  const stood = across ? new Map([...el.children].map((x) => [x, [x.offsetLeft, x.offsetTop, x.offsetWidth]])) : null;
  if (el.className !== state && typeof state === "string") {
    if (el.classList.contains("dot")) cx.popped.push(el);
    if (el.classList.contains("st")) {
      el.getAnimations().forEach((a) => a.cancel());
      if (el.classList.contains("on")) pops(el, 0.7);
    }
  }
  if (grew) mv(el, [{ scale: "0" }, { scale: "1" }], 260, 0, "cubic-bezier(.2,1.6,.3,1)");
  children(el, to, cx);
  // a row of prints keeps its places while one of them goes; `leave` closes it up
  const goes = across ? [...el.children].filter((x) => x.leaving) : [];
  if (goes.length && +was > +across) {
    el.dataset.n = across;
    el.style.setProperty("--n", was);
  } else if (goes.length && el.children.length > +across)
    // where others take its place, it goes over them: a place more would wrap the row
    for (const x of goes) {
      const [left, top, width] = stood.get(x) || [0, 0, 0];
      Object.assign(x.style, { position: "absolute", left: `${left}px`, top: `${top}px`, width: `${width}px` });
    }
};
const children = (el, to, cx) => {
  const pool = new Map();
  for (const n of [...el.childNodes]) {
    if (n.leaving && cx.whole) n.remove();
    if (n.leaving || n.beside) continue;
    const k = keyOf(n);
    pool.has(k) ? pool.get(k).push(n) : pool.set(k, [n]);
  }
  const next = [...to.childNodes].map((n) => [n, pool.get(keyOf(n))?.shift()]);
  // what goes: with a movement where it stands, or at once
  for (const over of pool.values())
    for (const n of over) {
      if (n.nodeType === 1 && n.dataset.k && el.matches(".list,.grid,.series") && !calm() && !cx.whole) {
        n.leaving = true;
        cx.left.push(n);
      } else n.remove();
    }
  let here = el.firstChild;
  for (const [n, same] of next) {
    while (here && (here.leaving || here.beside)) here = here.nextSibling;
    if (!same) {
      el.insertBefore(n, here);
      cx.came.push(n);
      continue;
    }
    if (same === here) here = here.nextSibling;
    else {
      el.insertBefore(same, here);
      cx.moved = true;
    }
    if (same.nodeType === 3) {
      if (same.data !== n.data) {
        same.data = n.data;
        if (el.nodeName === "H1") cx.title = el;
      }
    } else if (same.nodeType === 1) element(same, n, cx);
  }
};
/** Make `el` what `html` says; with `whole`, all of it at once, for whoever moves it as one. */
export const patch = (el, html, { whole = false } = {}) => {
  const to = document.createElement("template");
  to.innerHTML = html;
  const cx = { turned: [], popped: [], came: [], left: [], moved: false, title: null, whole }, slide = whole ? () => {} : places(el);
  children(el, to.content, cx);
  slide(cx.moved ? 720 : 380);
  cx.left.forEach((e) => leave(e, el));
  cx.turned.forEach(([cv, was]) => turn(cv, was));
  cx.popped.forEach((e) => pops(e));
  for (const n of cx.came) {
    if (n.nodeType !== 1) continue;
    [...(n.matches("canvas[data-p]") ? [n] : []), ...n.querySelectorAll("canvas[data-p]")].forEach(rest);
    if (whole) continue;
    if (n.matches("s")) mv(n, [{ backgroundSize: "0 1.5px" }, { backgroundSize: "100% 1.5px" }], 420, 100);
    else if (n.matches(".r")) mv(n, [{ opacity: 0, transform: "translate(8px,6px)" }, { opacity: 1, transform: "none" }], 550, 0, SPRING);
    else rows(n);
  }
  if (cx.title && !whole) titles(cx.title.parentElement);
  beats(el);
  return cx;
};
export { put, puff, touch, OUT };
