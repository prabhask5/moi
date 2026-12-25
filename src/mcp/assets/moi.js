/* moi's own pages: moving between them, reading them again and changing in place only what changed,
   passkeys and the PIN, approving, and moi not answering. ARCHITECTURE.md § The connector (moi's own
   pages). No library; the prints are prints.js, every other motion is the stylesheet's. */
const d = document, P = window.moiPrints;
const $ = (s, r = d) => r.querySelector(s), $$ = (s, r = d) => [...r.querySelectorAll(s)];
const wide = matchMedia("(min-width: 900px)");
const main = () => $("#main"), page = () => d.body.dataset.page;
const pause = (t) => new Promise((ok) => setTimeout(ok, t));
// a time that is none with Reduce Motion
const ms = (t) => (P.still.matches ? 0 : t);
const parse = (text) => new DOMParser().parseFromString(text, "text/html");

// the browser's offset from UTC, for the server's clock times
try { d.cookie = `moi_tz=${-new Date().getTimezoneOffset()}; Path=/; SameSite=Strict; Secure; Max-Age=31536000`; } catch { /* cookies off: times are UTC */ }
navigator.serviceWorker?.register("/sw.js", { scope: "/" }).catch(() => {});

// ------------------------------------------------------------------ the prints of a page
let printed = false;
const pictures = P.load(fetch($("meta[name=prints]").content).then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error("no pictures"))))).then(() => { printed = true; });
const large = (root = main()) => P.large(root).filter((c) => c.clientWidth);
// a small print is drawn when it comes near the screen: a day's calls can be hundreds
const near = new IntersectionObserver((seen) => seen.forEach((e) => {
  if (!e.isIntersecting) return;
  near.unobserve(e.target);
  pictures.then(() => P.settle(e.target.parentElement)).catch(() => {});
}), { rootMargin: "300px" });
const small = (root = d) => $$("canvas.s", root).forEach((c) => near.observe(c));
/** The prints of a page that has just come: out of the even dots, or out of the prints that were there. */
const comes = (was, back) => {
  const prints = large();
  if (was === "waiting") return prints.forEach(P.wait);
  if (!was?.length || !printed) {
    prints.forEach(P.wait);
    pictures.then(() => prints.forEach((c, i) => c.isConnected && P.develop(c, i * 90))).catch(() => {});
  } else prints.forEach((c, i) => P.morph(c, was[i % was.length], i * 40, back ? 0 : 1));
  if (page() === "home") calls(1300);
  if (page() === "down") setTimeout(() => page() === "down" && large().forEach(P.slip), 950);
};
// the telephones that ring
const calls = (after) => pictures.then(() => pause(after)).then(() => page() === "home" && large().filter((c) => c.dataset.v !== "ghost").forEach((c, i) => P.ring(c, i * 150))).catch(() => {});

// ------------------------------------------------------------------ fetching
const get = async (url) => {
  const r = await fetch(url, { headers: { Accept: "text/html" }, credentials: "same-origin", cache: "no-store" });
  if (r.status >= 500) throw new Error("down");
  return { doc: parse(await r.text()), url: r.url || url };
};
const json = async (url, body) => {
  const o = { credentials: "same-origin", headers: { Accept: "application/json" } };
  if (body !== undefined) Object.assign(o, { method: "POST", body: JSON.stringify(body), headers: { ...o.headers, "Content-Type": "application/json" } });
  const r = await fetch(url, o);
  return r.json().catch(() => ({ ok: false, stay: true, error: `moi answered ${r.status}: try again` }));
};

// ------------------------------------------------------------------ changing in place
// `served` is the page as the server last gave it. What differs between it and the next one is
// changed where it stands; what a person typed, chose or touched is theirs, and stays.
let served = parse(d.documentElement.outerHTML);
const leaving = new WeakSet(), ours = new WeakSet();
const key = (n) => (n.nodeType === 1 && (n.dataset.k || n.dataset.pk)) || "";
const same = (a, b) => a.nodeName === b.nodeName && key(a) === key(b);
const kids = (n) => [...n.childNodes].filter((c) => !leaving.has(c) && !ours.has(c));
const roll = (el, to) => {
  const from = el.textContent;
  if (P.still.matches || from === to) { el.textContent = to; return; }
  const num = d.createElement("span");
  num.className = "num";
  num.append(...[from, to].map((t) => Object.assign(d.createElement("span"), { textContent: t })));
  el.replaceChildren(num);
  setTimeout(() => { el.textContent = to; }, 420);
};
let inked = 0;
const reprint = (cv, to) => {
  const was = P.rests(cv), next = { n: to.dataset.n, v: to.dataset.v, thin: to.dataset.thin ?? null };
  const at = inked++;
  if (cv.classList.contains("s") || !cv.clientWidth) { P.turnInto(cv, next); P.settle(cv.parentElement); }
  else if (was.n !== next.n) { P.turnInto(cv, next); P.morph(cv, was, at * 40); }
  else if (next.v === "ghost" && was.v !== "ghost") { P.turnInto(cv, next); P.lift(cv, was.v, at * 120); }
  else if (was.v !== next.v) P.ink(cv, next.v, at * 260);
  else { P.turnInto(cv, next); P.settle(cv.parentElement); }
};
/** The prints of a series after one came or went: the others make room. */
const room = (series, before) => {
  if (P.still.matches) return;
  for (const c of P.large(series)) {
    const was = before.get(c), r = c.getBoundingClientRect();
    if (was) c.animate([{ transform: `translateX(${was.left + was.width / 2 - r.left - r.width / 2}px)` }, { transform: "none" }], { duration: 560, easing: "cubic-bezier(.2,1,.3,1)" });
  }
};
const places = (el) => new Map(P.large(el).map((c) => [c, c.getBoundingClientRect()]));
const goes = (n) => {
  leaving.add(n);
  if (n.nodeType !== 1 || P.still.matches) return n.remove();
  if (n.matches(".series>canvas")) {
    const series = n.parentElement;
    return void P.gone(n).then(() => { const before = places(series); n.remove(); room(series, before); });
  }
  if (n.matches(".body")) return leaves(n);
  n.classList.add("going");
  setTimeout(() => n.remove(), 250);
};
const patch = (live, was, is) => {
  if (was.isEqualNode(is)) return;
  if (live.nodeType !== 1) { live.data = is.data; return; }
  if (live.nodeName === "CANVAS") return reprint(live, is);
  for (const a of is.attributes) if (was.getAttribute(a.name) !== a.value) live.setAttribute(a.name, a.value);
  for (const a of was.attributes) if (!is.hasAttribute(a.name)) live.removeAttribute(a.name);
  if (live.matches(".st.on")) live.classList.add("now");
  if (is.dataset.num !== undefined) return roll(live, is.textContent);
  const A = [...was.childNodes], B = [...is.childNodes], L = kids(live);
  // something else put its own nodes here (a password manager does): what the server says, whole
  if (A.length !== L.length || A.some((a, i) => a.nodeName !== L[i].nodeName)) return live.replaceChildren(...d.importNode(is, true).childNodes);
  if (A.length === B.length && A.every((a, i) => same(a, B[i]))) { A.forEach((a, i) => patch(L[i], a, B[i])); return; }
  const free = new Set(A.keys()), fresh = [], prints = live.matches(".series") ? places(live) : null;
  const list = B.map((b) => {
    const i = [...free].find((k) => same(A[k], b));
    if (i === undefined) { const n = d.importNode(b, true); fresh.push(n); return n; }
    free.delete(i);
    patch(L[i], A[i], b);
    return L[i];
  });
  free.forEach((i) => goes(L[i]));
  let at = live.firstChild;
  const on = () => { while (at && (leaving.has(at) || ours.has(at))) at = at.nextSibling; };
  for (const n of list) { on(); if (n === at) at = at.nextSibling; else live.insertBefore(n, at); }
  for (const n of fresh) if (n.nodeType === 1 && n.nodeName !== "CANVAS") n.classList.add(n.matches(".body") ? "enter" : "new", ...(n.matches(".body") ? ["arrive"] : []));
  small(live);
  if (prints && fresh.length) { room(live, prints); pictures.then(() => fresh.forEach((c) => P.develop(c, 200))).catch(() => {}); }
};
/** What stands around a page: its attributes, the title, the rail, the tabs, the chip. */
const around = (doc) => {
  d.title = doc.title;
  for (const n of d.body.getAttributeNames()) if (n.startsWith("data-")) d.body.removeAttribute(n);
  for (const a of doc.body.attributes) d.body.setAttribute(a.name, a.value);
  for (const part of [".rail", ".tabs", ".top"]) if ($(part) && $(part, doc)) patch($(part), $(part, served) || $(part, doc), $(part, doc));
};

// ------------------------------------------------------------------ page to page
const leaves = (old, back) => {
  old.style.cssText = `position:absolute;left:0;right:0;top:${old.offsetTop - scrollY}px`;
  old.classList.remove("enter", "arrive", "back");
  old.classList.add("leave", ...(back ? ["back"] : []));
  old.inert = true;
  leaving.add(old);
  setTimeout(() => old.remove(), ms(230));
};
/** A page in place of the one shown. `how`: back, or still (what was on its way has come). */
const show = (doc, how = {}) => {
  digits = "";
  delete main().dataset.step;
  const next = $("#main", doc), now = main();
  const was = how.shape ? "waiting" : waiting ? [] : large().map(P.rests);
  if (doc.body.dataset.frame !== d.body.dataset.frame) {
    around(doc);
    d.body.replaceChildren(...d.importNode(doc.body, true).childNodes);
    served = doc;
    scrollTo(0, 0);
  } else {
    around(doc);
    const old = $$(":scope>.body", now).filter((b) => !leaving.has(b)), from = scrollY;
    const nodes = [...d.importNode(next, true).childNodes];
    old.forEach((b) => (how.still ? b.remove() : leaves(b, how.back)));
    $$(":scope>.series", now).forEach((x) => x.remove());
    now.prepend(...nodes);
    now.className = next.className;
    if (!how.shape) served = doc;
    if (from) scrollTo(0, 0);
  }
  $$(":scope>.body", main()).filter((b) => !leaving.has(b)).forEach((b) => b.classList.add("arrive", ...(how.still ? [] : ["enter"]), ...(how.back ? ["back"] : [])));
  small();
  const says = $("[data-for]");
  if (says && held) { says.hidden = false; $("b", says).textContent = held.says; }
  comes(was, how.back);
  const h = $("h1", main());
  if (h && !how.first) { h.tabIndex = -1; h.focus({ preventScroll: true }); }
  if (!how.shape) remember(how.url);
};
// what each page looked like last: the waiting shape has the size and place of what comes
const shapes = new Map();
const remember = (url = location.href) => shapes.set(new URL(url, location.href).pathname, { page: page(), prints: large().length, n: $(".series", main())?.className, rows: Math.min(6, $$(".blocks>*", main()).length) || 3 });
const shape = (url) => {
  const path = new URL(url, location.href).pathname, to = shapes.get(path) || { page: path === "/" ? "home" : path.split("/")[1], n: "series n3", prints: 3, rows: 3 };
  if (lost || d.body.dataset.frame !== "app") return;
  const doc = parse(`<title>moi</title><body data-frame="app"><main id="main"><div class="series"></div><div class="body skel"><div class="g"><div class="ht t1"></div><div class="ht t2"></div><div class="ht t3"></div>${'<div class="ht"></div>'.repeat(to.rows)}<p class="vh" role="status">Reading from the server</p></div></div></main></body>`);
  doc.title = d.title;
  doc.body.dataset.page = to.page;
  const series = $(".series", doc);
  series.className = to.n || "series n3";
  for (let i = 0; i < to.prints; i++) series.append(Object.assign(doc.createElement("canvas"), { className: "pr" }));
  $$("canvas", series).forEach((c) => Object.assign(c.dataset, { n: "phone", v: "ghost" }));
  show(doc, { shape: true });
  waiting = true;
};
const ORDER = ["/", "/grants", "/activity", "/passkeys"];
let held = null; // the approval the PIN is typed for, and what its page held: from that page only
let digits = "", turn = 0, waiting = false, timer = 0, busy = false, step = history.state?.step || 0;
const go = async (url, o = {}) => {
  const me = ++turn, to = new URL(url, location.href);
  if (to.pathname !== "/pin") held = null;
  clearTimeout(timer);
  const back = o.back ?? (ORDER.includes(to.pathname) && ORDER.indexOf(to.pathname) < ORDER.indexOf(location.pathname));
  waiting = false;
  // the place that was tapped is the one shown as the page's, at once
  if (ORDER.includes(to.pathname)) $$(".tabs a, .rail .to").forEach((a) => a.toggleAttribute("aria-current", false) || (a.pathname === to.pathname && a.setAttribute("aria-current", "page")));
  const slow = setTimeout(() => me === turn && shape(to), 150);
  try {
    const r = await get(to);
    clearTimeout(slow);
    if (me !== turn) return;
    if (o.push) history.pushState({ step: ++step }, "", r.url);
    answered(true);
    show(r.doc, { back, still: waiting, url: r.url });
    waiting = false;
    next();
  } catch {
    clearTimeout(slow);
    if (me !== turn) return;
    if (o.push) history.pushState({ step: ++step }, "", to);
    down(true);
    // what was there belongs to another address: the next answer is the page itself
    lost = [];
  }
};
const visit = (url) => go(url, { push: true });
addEventListener("popstate", (e) => { const to = e.state?.step || 0, back = to < step; step = to; go(location.href, { back }); });

// ------------------------------------------------------------------ reading again
// every 10 s; sooner where something is happening: a change being made, a window that is open
const every = () => ({ applying: 400, root: 2000, writes: 2000 })[page()] || 10_000;
const next = () => { clearTimeout(timer); if (d.body.dataset.frame === "app") timer = setTimeout(again, every()); };
const again = async (quiet) => {
  clearTimeout(timer);
  if (d.hidden || (busy && !quiet)) return next();
  const me = turn;
  try {
    const r = await get(location.href);
    if (me !== turn) return;
    // a passkey asked for meanwhile is for what the page shows: it stays as it is until that is answered
    if (busy && !quiet) return next();
    answered();
    const now = main(), had = +($(".tabs em")?.textContent || 0);
    if (r.doc.body.dataset.frame !== d.body.dataset.frame) return show(r.doc);
    inked = 0;
    const lines = $$(".ln", now).length;
    patch(now, $("#main", served), $("#main", r.doc));
    around(r.doc);
    served = r.doc;
    if (page() === "root" && $$(".ln", now).length > lines) large().forEach((c) => P.puff(c, 0, [0.5, 1]));
    else if (every() === 10_000 && !inked && !P.moving) large().forEach((c, i) => P.puff(c, i * 120));
    if (page() === "home" && +($(".tabs em")?.textContent || 0) > had) calls(900);
    next();
  } catch { if (me === turn) down(); }
};
d.addEventListener("visibilitychange", () => { if (!d.hidden && !lost && d.body.dataset.frame === "app") again(); });

// ------------------------------------------------------------------ not answering
let lost = null, failed = 0, last = Date.now(), counting = 0;
const able = (yes) => $$("[data-approve] .k").forEach((b) => { b.disabled = !yes; });
const answered = (moved) => {
  failed = 0;
  last = Date.now();
  clearInterval(counting);
  able(true);
  if (!lost) return;
  const kept = lost;
  lost = null;
  $(".top")?.replaceChildren(...d.importNode($(".top", served), true).childNodes);
  if (moved) return;
  // what was there comes back as it was left, and is then brought up to date
  const plug = large().map(P.rests);
  around(served);
  main().replaceChildren(...kept);
  able(true);
  large().forEach((c, i) => P.morph(c, plug[0], i * 40, 0));
};
const down = (now) => {
  clearTimeout(timer);
  clearInterval(counting);
  failed += 1;
  able(false);
  if (!lost && (now || failed > 1)) {
    lost = [...main().childNodes].filter((n) => !leaving.has(n));
    const t = new Date(last).toTimeString().slice(0, 5);
    const doc = parse(`<body data-page="down" data-frame="${d.body.dataset.frame}"><header class="top"><a class="logo" href="/" data-nav>moi</a><span class="chip off"><i></i>not reachable</span></header><main id="main"><div class="series n1"><canvas class="pr" data-n="plug" data-v="a" data-thin="12" data-slip></canvas></div><div class="body arrive"><div class="g"><h1>moi isn't answering</h1><p class="q">${navigator.onLine ? "Your device has signal, but the server doesn't reply." : "This device has no network."} Nothing waits on you meanwhile: an approval only runs when you press it.</p><div class="blocks"><div class="card row"><i class="st run"></i><div class="g"><b>Trying again in <span data-count>10</span> s</b><span class="q sm">last answer ${t}</span></div></div></div><button class="btn after" type="button" data-try>Try now</button></div></div></main></body>`);
    const was = large().map(P.rests), top = $(".top");
    d.body.dataset.page = "down";
    d.body.removeAttribute("data-bar");
    if (top) top.replaceChildren(...d.importNode($(".top", doc), true).childNodes);
    main().replaceChildren(...d.importNode($("#main", doc), true).childNodes);
    scrollTo(0, 0);
    comes(was);
  }
  let left = 10;
  counting = setInterval(() => {
    left -= 1;
    const n = $("[data-count]");
    if (n) n.textContent = Math.max(1, left);
    if (left <= 0) { clearInterval(counting); retry(); }
  }, 1000);
};
const retry = () => (lost && !lost.length ? go(location.href) : again(true));

// ------------------------------------------------------------------ passkeys
const bytes = (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0)).buffer;
const text = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const FACE = '<svg viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" aria-hidden="true"><path d="M6 20V12a6 6 0 0 1 6-6h8M44 6h8a6 6 0 0 1 6 6v8M58 44v8a6 6 0 0 1-6 6h-8M20 58h-8a6 6 0 0 1-6-6v-8"/><path class="fc" stroke="var(--pink)" d="M23 24v5M41 24v5M32 25v11h-3M24 43c5 5 11 5 16 0"/></svg>';
/** The sheet while the device looks: the key's inks change once a beat, or stay with Reduce Motion.
 *  Closed with how it went. */
const sheet = () => {
  const word = d.body.dataset.verifier, el = d.createElement("section");
  el.className = "sheet";
  el.setAttribute("role", "status");
  el.innerHTML = `<canvas class="pr" data-n="key" data-v="${P.still.matches ? "a" : "pd"}"></canvas><div>${FACE}<p><b></b><span class="q sm">your passkey for ${location.hostname}</span></p></div>`;
  $("b", el).textContent = word === "your passkey" ? "Your passkey" : word;
  d.body.append(el);
  const cv = $("canvas", el);
  P.settle(el);
  let i = 0;
  const beat = !P.still.matches && setInterval(() => P.ink(cv, ["a", "c", "b", "d"][i++ % 4], 0, 400), 480);
  return async (ok) => {
    clearInterval(beat);
    if (ok) P.puff(cv, 0, [0.4, 0.6], 600); else P.no(cv);
    await pause(ms(420));
    el.classList.add("away");
    setTimeout(() => el.remove(), ms(260));
  };
};
const say = (words) => {
  let p = $(".said-error");
  if (!p) {
    p = Object.assign(d.createElement("p"), { className: "said-error sm" });
    p.setAttribute("role", "alert");
    ours.add(p);
    ($(".panel") || $("form[data-pinpad]") || $(".body>.g", main())).append(p);
  }
  p.textContent = words;
};
/** Ask moi for a challenge for `purpose`, have the device sign it, and send it with `form`. */
const passkey = async (purpose, form = {}, extra = {}) => {
  if (busy) return null;
  $(".said-error")?.remove();
  if (!window.PublicKeyCredential) { say("This browser can't use passkeys: use your moi PIN."); return null; }
  busy = true;
  const close = sheet();
  try {
    const o = await json(`/api/webauthn?purpose=${encodeURIComponent(purpose)}`);
    if (!o.ok) throw new Error(o.error);
    const q = o.create || o.get, challenge = q.challenge, ids = (l) => l.map((x) => ({ type: x.type, id: bytes(x.id) }));
    q.challenge = bytes(challenge);
    let k, response;
    if (o.create) {
      q.user.id = bytes(q.user.id);
      q.excludeCredentials = ids(q.excludeCredentials);
      k = await navigator.credentials.create({ publicKey: q });
      response = { clientDataJSON: text(k.response.clientDataJSON), attestationObject: text(k.response.attestationObject) };
    } else {
      q.allowCredentials = ids(q.allowCredentials);
      k = await navigator.credentials.get({ publicKey: q });
      response = { clientDataJSON: text(k.response.clientDataJSON), authenticatorData: text(k.response.authenticatorData), signature: text(k.response.signature), userHandle: k.response.userHandle ? text(k.response.userHandle) : null };
    }
    const r = await json("/api/webauthn", { purpose, challenge, credential: { id: k.id, rawId: text(k.rawId), type: k.type, response }, form, ...extra });
    if (!r.ok) throw new Error(r.error);
    close(true);
    return r;
  } catch (e) {
    close(false);
    say(e.name === "NotAllowedError" ? "Your passkey was not used, so nothing happened. Try again when you like." : e.name === "InvalidStateError" ? "This device has a passkey for moi already." : e.message);
    return null;
  } finally { busy = false; }
};
const after = (r) => {
  if (r?.go) { if (r.go.startsWith("/")) visit(r.go); else location.href = r.go; }
  else if (r) again();
};
// both places a reason can be typed have one name: the one that was used counts
const typed = (f) => { const o = {}; new FormData(f).forEach((v, k) => { o[k] = o[k] || v; }); return o; };

// ------------------------------------------------------------------ approving and denying
const approve = async (f, answer) => {
  const id = f.dataset.approve;
  if (answer === "deny" && !wide.matches && !main().dataset.step) {
    main().dataset.step = "deny";
    scrollTo({ top: 0 });
    $("#why").focus({ preventScroll: true });
    return;
  }
  const r = await passkey(`${answer}:${id}`, typed(f));
  if (!r) return again(true);
  if (answer === "approve" && $("input[type=password]", main())) { large().forEach(P.seal); await pause(ms(1300)); }
  delete main().dataset.step;
  again(true);
};
const windowed = (r) => {
  const until = $("[data-until]"), h = +r.value, t = new Date(Date.now() + h * 3600e3);
  until.classList.toggle("on", !!h);
  until.textContent = `${h ? `Until ${t.toTimeString().slice(0, 5)}. ` : ""}Root, secrets, undos, questions and data gone for good still ask.`;
};

// ------------------------------------------------------------------ the PIN
const press = async (k) => {
  const f = $("[data-pinpad]"), inks = f.dataset.pinpad.split(" "), locks = large();
  if (digits.length === 6) return;
  if (k === "⌫") {
    if (!digits) return;
    digits = digits.slice(0, -1);
    const cv = locks[digits.length], v = cv.dataset.v;
    P.turnInto(cv, { v: "ghost" });
    return P.lift(cv, v);
  }
  P.ink(locks[digits.length], inks[digits.length], 0, 320);
  digits += k;
  if (digits.length < 6) return;
  const body = { pin: digits, then: $("[name=then]", f).value || "/", ...(held && { purpose: held.purpose, form: held.form }) };
  const r = await json("/pin", body).catch(() => ({ stay: true, error: "moi isn't answering: try again" }));
  await pause(ms(350));
  digits = "";
  if (r.ok) {
    held = null;
    locks.forEach((c, i) => P.puff(c, i * 50, [0.5, 0.5], 500));
    await pause(ms(600));
    return visit(r.go || body.then);
  }
  // the PIN was right, and the approval is not as it was: back to its page, which shows how it is
  if (r.left === undefined && !r.stay && !r.locked) { await visit(body.then); return say(r.error); }
  say(r.left === undefined ? r.error : `That's not it. ${r.left} ${r.left === 1 ? "try" : "tries"} left.`);
  locks.forEach((c, i) => P.no(c, () => { const v = c.dataset.v; P.turnInto(c, { v: "ghost" }); P.lift(c, v, i * 40); }));
  if (r.locked) go(location.href);
};
addEventListener("keydown", (e) => {
  // Enter in a field is the form's main answer, never its first button (Deny, Cancel)
  if (e.key === "Enter" && e.target.matches?.("input") && e.target.form) { e.preventDefault(); return $(".k", e.target.form).click(); }
  if (!$("[data-pinpad]") || e.metaKey || e.ctrlKey || e.altKey) return;
  if (/^\d$/.test(e.key)) press(e.key); else if (e.key === "Backspace") press("⌫");
});

// ------------------------------------------------------------------ what a person does
const end = async (f) => {
  const r = await fetch(f.action, { method: "POST", credentials: "same-origin", body: new URLSearchParams() }).catch(() => null);
  if (!r) return down();
  if (!r.ok) return say((await r.json().catch(() => ({}))).error || "It did not end: try again.");
  if (!["root", "writes"].includes(page())) return again(true);
  await Promise.all(large().map((c) => P.gone(c, [0.5, 1.2])));
  visit("/grants");
};
d.addEventListener("click", async (e) => {
  const t = e.target.closest?.("a[data-nav],a[data-pin],button,.series>canvas");
  if (!t || e.button || e.metaKey || e.ctrlKey || e.shiftKey) return;
  const o = t.dataset;
  if (t.nodeName === "CANVAS") return printed && P.touch(t);
  if (o.pin) {
    const f = $("[data-approve]");
    e.preventDefault();
    if (!f.reportValidity()) return;
    held = { purpose: o.pin, form: typed(f), says: f.dataset.asks };
    return visit(t.href);
  }
  if (t.nodeName === "A") { e.preventDefault(); return visit(t.href); }
  if (o.key) return press(o.key);
  if (o.back !== undefined) { delete main().dataset.step; return scrollTo({ top: 0 }); }
  if (o.try !== undefined) { clearInterval(counting); return retry(); }
  if (o.signin) return after(await passkey("signin", {}, { then: o.signin }));
  if (o.register) { const r = await passkey(o.register); return r && (o.register === "add" ? again() : after(r)); }
  if (o.deny) return (await passkey(`deny:${o.deny}`)) && again();
});
d.addEventListener("submit", async (e) => {
  const f = e.target, answer = e.submitter?.value;
  if (answer === "cancel") { e.preventDefault(); return after(await json(f.action, typed(f))); }
  if (f.dataset.approve) { e.preventDefault(); approve(f, answer); }
  else if (f.dataset.passkey) { e.preventDefault(); after(await passkey(f.dataset.passkey, typed(f))); }
  else if (f.dataset.end !== undefined) { e.preventDefault(); end(f); }
  else if (f.dataset.pinpad) e.preventDefault();
});
d.addEventListener("change", (e) => {
  const r = e.target;
  if (r.name === "window") return windowed(r);
  if (r.name !== "level") return;
  $("[data-said]").textContent = r.dataset.says;
  for (const i of $$("input[name=level]")) {
    for (const [c, on] of [[$("canvas", i.parentElement), i.dataset.on], [$(`.series [data-pk="${i.value}"]`), i.dataset.wall]]) {
      const v = i.checked ? on : i.dataset.off;
      if (c.dataset.v !== v) P.ink(c, v);
    }
  }
});

// ------------------------------------------------------------------ the first page
$$(".body").forEach((b) => b.classList.add("arrive"));
small();
if (page() === "down") {
  // nothing was read yet: the first answer is the page itself
  lost = null;
  down(true);
  lost = [];
} else {
  comes();
  remember();
  next();
}
