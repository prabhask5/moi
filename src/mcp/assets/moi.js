/* moi's own pages: moving between them, reading again, passkeys and the PIN, approving.
   ARCHITECTURE.md § The connector (moi's own pages). No library; every motion is the stylesheet's. */
(function () {
  "use strict";
  var d = document, w = window;
  var still = w.matchMedia("(prefers-reduced-motion: reduce)");
  var bar = d.querySelector(".prog"), band = d.querySelector(".band");
  var every = 10000, timer = 0, failing = 0, lastAnswer = Date.now();

  // the browser's offset from UTC, for the server's clock times
  try { d.cookie = "moi_tz=" + (-new Date().getTimezoneOffset()) + "; Path=/; SameSite=Strict; Secure; Max-Age=31536000"; } catch (e) {}
  if ("serviceWorker" in navigator) { navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(function () {}); }

  function $(s, r) { return (r || d).querySelector(s); }
  function all(s, r) { return Array.prototype.slice.call((r || d).querySelectorAll(s)); }
  function main() { return $("#main"); }

  // ------------------------------------------------------------------ the bar along the top
  var shown = 0;
  function progress(p) {
    if (!bar) return;
    clearTimeout(shown);
    bar.classList.add("on");
    bar.firstChild.style.width = Math.round(Math.max(0, Math.min(1, p)) * 100) + "%";
    if (p >= 1) shown = setTimeout(function () { bar.classList.remove("on"); bar.firstChild.style.width = "0"; }, 350);
  }

  // ------------------------------------------------------------------ fetching, with the waiting shape after 150 ms
  function get(url, part) {
    var h = { "Accept": "text/html" };
    if (part) h["X-Moi-Part"] = "main";
    return fetch(url, { headers: h, credentials: "same-origin", cache: "no-store" }).then(function (r) {
      return r.text().then(function (t) { return { status: r.status, text: t, url: r.url }; });
    });
  }
  function json(url, body) {
    var o = { credentials: "same-origin", headers: { "Accept": "application/json" } };
    if (body !== undefined) { o.method = "POST"; o.headers["Content-Type"] = "application/json"; o.body = JSON.stringify(body); }
    return fetch(url, o).then(function (r) { return r.json().catch(function () { return { ok: false, error: "moi answered " + r.status }; }); });
  }
  function parse(text) { return new DOMParser().parseFromString(text, "text/html"); }

  var SKELETON = '<div class="skel" aria-hidden="true"><div class="ht sk1"></div><div class="ht sk2"></div><div class="ht sk3"></div><div class="ht sk4"></div><div class="ht sk5"></div></div><p class="q c skel sk6" role="status">Reading from the server…</p>';

  // ------------------------------------------------------------------ page to page
  function swap(doc, url, push) {
    var next = doc.querySelector("#main");
    // a page of another frame (the sign-in, the setup link) is loaded whole
    if (!next || !!doc.querySelector(".tabs") !== !!$(".tabs")) { location.href = url; return; }
    var now = main();
    d.title = doc.title;
    d.body.dataset.page = doc.body.dataset.page || "";
    d.body.dataset.n = doc.body.dataset.n || "0";
    all("[data-nav][aria-current]").forEach(function (a) { a.removeAttribute("aria-current"); });
    var path = new URL(url, location.href).pathname;
    all(".tabs a, .rail a").forEach(function (a) {
      var p = a.getAttribute("href");
      if (p === path || (p !== "/" && path.indexOf(p) === 0) || (p === "/" && path.indexOf("/approve/") === 0)) a.setAttribute("aria-current", "page");
    });
    badge(doc.body.dataset.n);
    var top = doc.querySelector(".top"), here = $(".top");
    if (top && here) here.innerHTML = top.innerHTML;
    var finish = function () {
      now.className = "enter";
      now.innerHTML = next.innerHTML;
      if (push) history.pushState({}, "", url);
      w.scrollTo(0, 0);
      wire(now);
      setTimeout(function () { now.className = "arrive"; }, 460);
    };
    if (still.matches) { finish(); return; }
    now.className = "leave";
    setTimeout(finish, 220);
  }
  function go(url, push) {
    var t0 = Date.now(), waited = setTimeout(function () { main().innerHTML = SKELETON; progress(0.2); }, 150);
    progress(0.1);
    return get(url, true).then(function (r) {
      clearTimeout(waited);
      progress(1);
      answered();
      swap(parse(r.text), r.url || url, push);
      return Date.now() - t0;
    }).catch(function () { clearTimeout(waited); progress(1); down(); });
  }
  d.addEventListener("click", function (e) {
    var a = e.target.closest && e.target.closest("a[data-nav]");
    if (!a || e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
    var u = new URL(a.href, location.href);
    if (u.origin !== location.origin) return;
    e.preventDefault();
    go(u.href, true);
  });
  w.addEventListener("popstate", function () { go(location.href, false); });

  // ------------------------------------------------------------------ reading again, every 10 s
  function badge(n) {
    var i = $(".tabs a[href='/'] i");
    if (!i) return;
    if (n && n !== "0") { i.className = "n"; i.dataset.n = n; } else { i.className = ""; delete i.dataset.n; }
    var t = d.title.replace(/^\(\d+\) /, "");
    d.title = (n && n !== "0" ? "(" + n + ") " : "") + t;
  }
  function roll(el, to) {
    if (still.matches) { el.textContent = to; return; }
    var from = el.textContent;
    el.innerHTML = '<span class="num roll"><span></span><span></span></span>';
    var spans = el.firstChild.children; spans[0].textContent = from; spans[1].textContent = to;
    setTimeout(function () { el.textContent = to; }, 420);
  }
  // keyed: rows with a key the page had keep still; a new one arrives; numbers that changed roll
  function merge(now, next) {
    if (now.innerHTML === next.innerHTML) return;
    var had = {}, nums = {};
    all("[data-k]", now).forEach(function (o) { had[o.dataset.k] = true; });
    all("[data-n]", now).forEach(function (o) { nums[o.dataset.n] = o.textContent; });
    var scroll = w.scrollY;
    now.innerHTML = next.innerHTML;
    all("[data-k]", now).forEach(function (n) { if (!had[n.dataset.k] && !still.matches) n.classList.add("arrive-one"); });
    all("[data-n]", now).forEach(function (n) { var was = nums[n.dataset.n]; if (was !== undefined && was !== n.textContent) { var to = n.textContent; n.textContent = was; roll(n, to); } });
    wire(now);
    w.scrollTo(0, scroll);
  }
  function again() {
    clearTimeout(timer);
    if (d.hidden || busy) { timer = setTimeout(again, every); return; }
    if (band && !still.matches) { band.classList.remove("on"); void band.offsetWidth; band.classList.add("on"); }
    get(location.href, true).then(function (r) {
      answered();
      if (r.status >= 500) throw new Error("down");
      var doc = parse(r.text), next = doc.querySelector("#main");
      if (next && !busy) { badge(doc.body.dataset.n); merge(main(), next); }
      timer = setTimeout(again, every);
    }).catch(function () { down(); });
  }
  d.addEventListener("visibilitychange", function () { if (!d.hidden) again(); });

  // ------------------------------------------------------------------ not answering
  var saved = null, count = 0;
  function answered() {
    failing = 0; lastAnswer = Date.now();
    var off = $(".off-net");
    if (off) { off.remove(); }
    if (saved) { main().innerHTML = saved; saved = null; wire(main()); var chip = $(".top .chip"); if (chip && chip.dataset.was) chip.outerHTML = chip.dataset.was; }
    all("[data-approve] .btn.k").forEach(function (b) { b.disabled = false; });
  }
  function down() {
    failing++;
    all("[data-approve] .btn.k").forEach(function (b) { b.disabled = true; });
    if (!saved && failing > 1) {
      saved = main().innerHTML;
      var last = new Date(lastAnswer), hh = ("0" + last.getHours()).slice(-2) + ":" + ("0" + last.getMinutes()).slice(-2);
      main().innerHTML = '<div class="c"><div class="ht circle" aria-hidden="true"></div><h1>moi isn\'t answering</h1><p class="q lead">Your device has signal, but the server doesn\'t reply. Nothing waits on you meanwhile: an approval only runs when you press it.</p><p class="q sm" role="status">Trying again in <span data-count>10</span> s · last answer ' + hh + '</p><button class="btn rule" type="button" data-try>Try now</button></div>';
      var c = $("[data-try]"); if (c) c.onclick = function () { again(); };
      var chip = $(".top .chip"); if (chip) { chip.dataset.was = chip.outerHTML; chip.className = "chip p"; chip.textContent = "not reachable"; }
    }
    count = 10;
    clearInterval(down.tick);
    down.tick = setInterval(function () {
      count = count > 1 ? count - 1 : 10;
      var n = $("[data-count]"); if (n) n.textContent = count;
      if (count === 10) { clearInterval(down.tick); again(); }
    }, 1000);
  }

  // ------------------------------------------------------------------ passkeys
  function bytes(s) { s = s.replace(/-/g, "+").replace(/_/g, "/"); while (s.length % 4) s += "="; var b = atob(s), u = new Uint8Array(b.length); for (var i = 0; i < b.length; i++) u[i] = b.charCodeAt(i); return u.buffer; }
  function text(buf) { var u = new Uint8Array(buf), s = ""; for (var i = 0; i < u.length; i++) s += String.fromCharCode(u[i]); return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""); }
  function sheet(on) { var s = $(".sheet"); if (s) { s.classList.toggle("on", on); s.setAttribute("aria-hidden", on ? "false" : "true"); } }
  function say(msg) {
    var p = $(".said-error");
    if (!p) { p = d.createElement("p"); p.className = "q said-error rule"; p.setAttribute("role", "alert"); (d.querySelector("form, main") || d.body).appendChild(p); }
    p.textContent = msg;
  }
  var busy = false;
  // ask moi for a challenge for `purpose`, have the device sign it, send it with `form`
  function passkey(purpose, form, extra) {
    if (!w.PublicKeyCredential) { return Promise.reject(new Error("This browser can't use passkeys: use your moi PIN.")); }
    busy = true;
    return json("/api/webauthn?purpose=" + encodeURIComponent(purpose)).then(function (o) {
      if (!o.ok) throw new Error(o.error);
      var p;
      if (o.create) {
        var c = o.create;
        c.challenge = bytes(c.challenge); c.user.id = bytes(c.user.id);
        c.excludeCredentials = c.excludeCredentials.map(function (x) { return { type: x.type, id: bytes(x.id) }; });
        p = navigator.credentials.create({ publicKey: c }).then(function (k) {
          return { id: k.id, rawId: text(k.rawId), type: k.type, response: { clientDataJSON: text(k.response.clientDataJSON), attestationObject: text(k.response.attestationObject) } };
        });
      } else {
        var g = o.get;
        g.challenge = bytes(g.challenge);
        g.allowCredentials = g.allowCredentials.map(function (x) { return { type: x.type, id: bytes(x.id) }; });
        p = navigator.credentials.get({ publicKey: g }).then(function (k) {
          return { id: k.id, rawId: text(k.rawId), type: k.type, response: { clientDataJSON: text(k.response.clientDataJSON), authenticatorData: text(k.response.authenticatorData), signature: text(k.response.signature), userHandle: k.response.userHandle ? text(k.response.userHandle) : null } };
        });
      }
      var challenge = o.create ? o.create.challenge : o.get.challenge;
      return p.then(function (cred) {
        var body = { purpose: purpose, challenge: text(challenge), credential: cred, form: form || {} };
        for (var k in extra || {}) body[k] = extra[k];
        return json("/api/webauthn", body);
      });
    }).then(function (r) { busy = false; if (!r.ok) throw new Error(r.error); return r; }, function (e) { busy = false; throw e; });
  }
  function formData(f) { var o = {}; new FormData(f).forEach(function (v, k) { o[k] = v; }); return o; }
  function after(r) {
    if (r.go) { if (r.go.indexOf("/") === 0) go(r.go, true); else location.href = r.go; }
    else if (r.reload) go(location.href, false);
  }

  // ------------------------------------------------------------------ approving
  function applying(id) {
    var rows = all('[data-k="changes"] .row');
    var poll = function () {
      json("/api/approve/" + id).then(function (s) {
        if (!s.ok) return;
        progress(s.total ? Math.min(0.95, (s.done + 0.5) / s.total) : 0.6);
        rows.forEach(function (r, i) {
          var st = r.querySelector("i");
          if (i < s.done && st.className !== "st on") st.className = "st on now";
          else if (i === s.done && s.state === "applying") st.className = "st run";
        });
        if (s.state === "applying") setTimeout(poll, 300);
        else { progress(1); go("/approve/" + id, false); }
      }).catch(function () { setTimeout(poll, 1000); });
    };
    poll();
  }
  function wireApprove(f) {
    var id = f.dataset.approve, reason = f.querySelector(".deny-only");
    var until = f.querySelector("[data-until]");
    all("input[name=window]", f).forEach(function (r) {
      r.addEventListener("change", function () {
        var h = +r.value;
        if (!until) return;
        if (!h) { until.textContent = "Root, secrets and data gone for good still ask."; return; }
        var t = new Date(Date.now() + h * 3600e3);
        until.textContent = "Until " + ("0" + t.getHours()).slice(-2) + ":" + ("0" + t.getMinutes()).slice(-2) + ". Root, secrets and data gone for good still ask.";
      });
    });
    f.addEventListener("submit", function (e) {
      e.preventDefault();
      var which = e.submitter && e.submitter.value;
      var data = formData(f);
      if (which === "deny") {
        if (reason && !reason.classList.contains("shown")) { reason.classList.add("shown"); reason.focus(); return; }
        passkey("deny:" + id, data).then(after).catch(function (er) { say(er.message); });
        return;
      }
      sheet(true);
      passkey("approve:" + id, data).then(function () {
        sheet(false);
        var head = $(".chip.p"); if (head) head.textContent = "approved · applying";
        all(".btns, fieldset, .deny-only, textarea, aside .rule", f).forEach(function (n) { n.remove(); });
        applying(id);
      }).catch(function (er) { sheet(false); say(er.message); });
    });
  }

  // ------------------------------------------------------------------ the PIN
  function wirePin(f) {
    var field = f.querySelector("input[name=pin]"), dots = all(".pins i", f), typed = "";
    var show = function () { dots.forEach(function (dt, i) { dt.className = i < typed.length ? "on" : ""; }); };
    var send = function () {
      var body = { pin: typed, then: (f.querySelector("[name=then]") || {}).value || "/" };
      var purpose = new URLSearchParams(location.search).get("purpose");
      if (purpose) body.purpose = purpose;
      json("/pin", body).then(function (r) {
        if (r.ok) { after(r.go ? r : { go: "/" }); return; }
        typed = ""; show();
        say(r.left !== undefined ? "That's not it. " + r.left + " tries left." : r.error);
      });
    };
    all("[data-key]", f).forEach(function (b) {
      b.addEventListener("click", function () {
        var k = b.dataset.key;
        if (k === "⌫") typed = typed.slice(0, -1); else if (typed.length < 6) typed += k;
        field.value = typed; show();
        if (typed.length === 6) send();
      });
    });
    field.addEventListener("input", function () { typed = field.value.replace(/\D/g, "").slice(0, 6); show(); if (typed.length === 6) send(); });
  }

  // ------------------------------------------------------------------ everything on a page
  function wire(root) {
    all("[data-approve]", root).forEach(wireApprove);
    all("[data-pinpad]", root).forEach(wirePin);
    all("[data-signin]", root).forEach(function (b) {
      b.onclick = function () { passkey("signin", {}, { then: b.dataset.signin }).then(after).catch(function (e) { say(e.message); }); };
    });
    all("[data-register]", root).forEach(function (b) {
      b.onclick = function () {
        var p = b.dataset.register;
        passkey(p === "add" ? "add" : p, {}).then(function (r) { after(p === "add" ? { reload: true } : r); }).catch(function (e) { say(e.message); });
      };
    });
    all("form[data-passkey]", root).forEach(function (f) {
      f.addEventListener("submit", function (e) {
        e.preventDefault();
        var which = e.submitter && e.submitter.value;
        if (which === "cancel") { f.submit(); return; }
        passkey(f.dataset.passkey, formData(f)).then(after).catch(function (er) { say(er.message); });
      });
    });
    all("form[data-confirm], form[action$='/end']", root).forEach(function (f) {
      if (f.dataset.passkey) return;
      f.addEventListener("submit", function (e) {
        e.preventDefault();
        fetch(f.action, { method: "POST", credentials: "same-origin", body: new URLSearchParams(new FormData(f)) }).then(function () { go(location.href, false); });
      });
    });
    all("[data-says]", root).forEach(function (seg) {
      var said = root.querySelector("[data-said]");
      all("input", seg).forEach(function (i) { i.addEventListener("change", function () { if (said) said.textContent = i.dataset.says; }); });
    });
    all(".prog.inline i[data-w]", root).forEach(function (i) { i.style.width = i.dataset.w + "%"; });
    all(".typing .row", root).forEach(function (r) {
      var c = r.querySelector(".cmd");
      if (c) r.style.setProperty("--t", Math.min(700, 20 * c.textContent.length) + "ms");
    });
    var applyingChip = $(".chip.p", root);
    if (applyingChip && /applying/.test(applyingChip.textContent)) {
      var id = location.pathname.split("/")[2]; if (id) applying(id);
    }
  }
  wire(d);
  timer = setTimeout(again, every);
})();
