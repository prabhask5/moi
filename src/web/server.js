/* Where the app's pages come from: moi on this server. ARCHITECTURE.md § The app (Live, Getting in). The
   state arrives by a stream while the page is looked at; everything else is asked. */
const API = "/api";
let tell = null, stream = null, offset = 0, last = null, numbers = null, beat = 0, away = 0, tries = 0;
export const now = () => Date.now() + offset;
const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const raw = (text) => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const failed = (message, more) => Object.assign(new Error(message), more);

/** Ask moi. What stands in front of it may want its own sign-in again: the page is loaded anew for that. */
const ask = async (path, body, at = API) => {
  let r;
  try {
    // a phone that was asleep may still hold a connection nothing comes over any more
    r = await fetch(at + path, { signal: AbortSignal.timeout(body === undefined ? 12000 : 25000), method: body === undefined ? "GET" : "POST", credentials: "same-origin", redirect: "manual", headers: body === undefined ? {} : { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  } catch {
    throw failed("moi can't be reached", { away: true });
  }
  if (r.type === "opaqueredirect") {
    location.reload();
    return new Promise(() => {});
  }
  const text = await r.text();
  let says = null;
  try {
    says = JSON.parse(text);
  } catch {
    throw failed("moi can't be reached", { away: true });
  }
  if (r.ok) return says;
  if (says.stopped) throw failed("moi has stopped", { stopped: true });
  if (says.signin) throw failed(says.error, { signin: true, again: says.again });
  if (says.pin) {
    location.assign(`/pin?then=${encodeURIComponent(location.pathname + location.search)}`);
    return new Promise(() => {});
  }
  throw failed(says.error || "moi can't do that", { title: "that did not work", left: says.left, locked: says.locked, status: r.status });
};

// ------------------------------------------------------------------ the state, live
const came = (state) => {
  if (state.now) offset = state.now * 1000 - Date.now();
  numbers = state.numbers;
  last = Math.floor(now() / 1000);
  return state;
};
export const state = async () => came(await ask("/state"));
export const listen = (t) => {
  tell = t;
  open();
};
const open = () => {
  shut();
  stream = new EventSource(`${API}/live`);
  const heard = (then) => (e) => {
    beat = Date.now();
    then(JSON.parse(e.data));
  };
  beat = Date.now();
  stream.addEventListener("state", heard((s) => {
    tries = 0;
    tell.take(came(s));
  }));
  stream.addEventListener("numbers", heard((n) => {
    if (n.now) offset = n.now * 1000 - Date.now();
    last = Math.floor(now() / 1000);
    numbers = n;
    tell.reads(n);
    drawn.forEach((g) => g());
  }));
  stream.addEventListener("moved", heard(() => tell.moved?.()));
  stream.addEventListener("trouble", heard((x) => tell.trouble?.(x.words)));
  stream.addEventListener("signin", () => location.reload());
  stream.onerror = () => gone();
};
const shut = () => {
  stream?.close();
  stream = null;
};
/** The stream broke: a moment later it is there again, or moi has stopped, or nothing answers. */
const gone = async () => {
  if (!stream) return;
  shut();
  if (document.hidden) return;
  try {
    tell.take(await state());
    open();
  } catch (e) {
    if (e.signin) return location.reload();
    if (e.stopped) {
      tell.stopped();
      clearTimeout(away);
      away = setTimeout(again, 5000);
      return;
    }
    // one try that fails is a hiccup of the network; what counts is the next
    if (tries++ < 1) return void setTimeout(() => (stream = {}, stream.close = () => {}, gone()), 1500);
    tell.lost(last);
    countdown(7);
  }
};
const countdown = (s) => {
  clearTimeout(away);
  if (s < 1) return void again();
  tell.tries(s);
  away = setTimeout(() => countdown(s - 1), 1000);
};
export const again = async () => {
  clearTimeout(away);
  shut();
  stream = { close: () => {} };
  tries = 1;
  await gone();
};
// a page nobody looks at is sent nothing; one that is looked at again is made new at once
document.addEventListener("visibilitychange", () => {
  if (!tell) return;
  if (!document.hidden) return void (stream ? Date.now() - beat > 3000 && again() : again());
  setTimeout(() => document.hidden && shut(), 20000);
});
addEventListener("online", () => tell && again());
setInterval(() => stream?.readyState === 1 && !document.hidden && Date.now() - beat > 12000 && gone(), 4000);

// ------------------------------------------------------------------ what the buttons ask
export const act = (what, about, proof) => ask("/act", { what, about, proof });
export const approval = (id) => ask(`/approval/${encodeURIComponent(id)}`);
export const feed = (grant, kind) => ask(`/feed/${encodeURIComponent(grant)}/${kind}`);
export const demo = (on) => (location.href = on ? "/demo/start" : "/demo/end");

// ------------------------------------------------------------------ who is here
const NO = { NotAllowedError: "closed", AbortError: "closed" };
const passkey = async (make) => {
  const began = performance.now();
  try {
    return await make();
  } catch (e) {
    // refused before anybody can have seen a question: the tap was too long ago for this browser
    const late = e.name === "NotAllowedError" && performance.now() - began < 350;
    throw failed(NO[e.name] || e.message, { closed: !!NO[e.name] && !late, late });
  }
};
/** Get ready to ask for the passkey, for one purpose: its answer is worth nothing for another. What comes
    back asks the device, as often as it takes. */
export const prove = async (purpose) => {
  const { get } = purpose === "terminal" ? await ask("/challenge", undefined, "/terminal") : await ask(`/webauthn?purpose=${encodeURIComponent(purpose)}`);
  return async () => {
    const key = await passkey(() => navigator.credentials.get({ publicKey: { ...get, challenge: raw(get.challenge), allowCredentials: get.allowCredentials.map((c) => ({ ...c, id: raw(c.id) })) } }));
    const r = key.response;
    return { purpose, challenge: get.challenge, credential: { id: key.id, type: key.type, response: { clientDataJSON: b64(r.clientDataJSON), authenticatorData: b64(r.authenticatorData), signature: b64(r.signature) } } };
  };
};
export const signin = (proof) => ask("/webauthn", proof);
export const signout = async () => {
  shut();
  tell = null;
  await ask("/signout", {});
};
export const pin = (typed) => ask("/pin", { pin: typed });
/** A passkey of this device: the first one with the link's code, another beside those there are. */
export const key = async (code) => {
  const purpose = code ? `setup:${code}` : "add";
  const { create } = await ask(`/webauthn?purpose=${encodeURIComponent(purpose)}`);
  const made = await passkey(() => navigator.credentials.create({ publicKey: { ...create, challenge: raw(create.challenge), user: { ...create.user, id: raw(create.user.id) }, excludeCredentials: create.excludeCredentials.map((c) => ({ ...c, id: raw(c.id) })) } }));
  await ask("/webauthn", { purpose, challenge: create.challenge, credential: { id: made.id, type: made.type, response: { clientDataJSON: b64(made.response.clientDataJSON), attestationObject: b64(made.response.attestationObject) } } });
};
/** This device rings: the browser asks, then moi sends the test; how long it took to arrive. */
export const rings = async () => {
  if (!("PushManager" in window)) throw failed(/iPhone|iPad/.test(navigator.userAgent) ? "Open moi from the Home Screen first: only there an iPhone lets it ring." : "This browser takes no pushes.");
  if ((await Notification.requestPermission()) !== "granted") throw failed("Notifications are off for moi on this device.");
  const worker = await navigator.serviceWorker.ready, { key: public_key } = await ask("/push");
  await (await worker.pushManager.getSubscription())?.unsubscribe();
  const s = await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: raw(public_key) });
  const began = performance.now();
  const rang = new Promise((ok, no) => {
    const late = setTimeout(() => no(failed("The test was sent and did not arrive within 20 seconds.")), 20000);
    navigator.serviceWorker.addEventListener("message", (e) => e.data === "rang" && (clearTimeout(late), ok((performance.now() - began) / 1000)), { once: true });
  });
  rang.catch(() => {});
  await ask("/push", s.toJSON());
  const took = await rang;
  await ask("/rang", {});
  return took;
};

// ------------------------------------------------------------------ pages nobody is signed in for
const query = () => new URLSearchParams(location.search);
export const before = async (to, ui) => {
  if (to.name === "setup") {
    const { until } = await ask(`/setup/${encodeURIComponent(to.arg)}`).catch((e) => {
      if (e.away || e.stopped) throw e;
      return { until: 0 };
    });
    // only an app on the Home Screen of an iPhone can ring, so that comes first there
    ui.setup = { gone: !until, step: /iPhone|iPad/.test(navigator.userAgent) && !ui.standalone ? 1 : 2, until };
  }
  if (to.name === "adding") {
    const g = await ask(`/adding${location.search}`), days = [1, 7, 30], at = (n) => Math.max(0, days.findLastIndex((d) => d <= n));
    ui.grant = { client: g.client, app: g.app, name: `${g.app}, ${ui.device}`, level: 2, days, first: g.days.map((d) => at(d.days)), until: at(g.days[2].days) };
  }
  if (to.name === "pin") Object.assign(ui.pin, await ask("/pin").catch(() => ({})));
};
export const grant = async (g, proof) => {
  if (!g) return location.assign((await ask("/authorize", Object.fromEntries(query()), "/oauth")).go);
  const purpose = `grant:${query().get("client_id")}`;
  const { go } = await ask("/webauthn", { ...(proof?.pin ? { proof } : proof), purpose, form: { ...Object.fromEntries(query()), level: g.level, days: g.days, name: g.name } });
  location.assign(go);
};
export const pairing = (of) => ask(`/pairing?${of}`).then((p) => ({ ...p, state: p.state === "no" ? "gone" : p.state })).catch(() => ({ state: "gone", signs: [] }));

// ------------------------------------------------------------------ graphs
const drawn = new Set(), LIVE = { mem: "mem", cpu: "cpu", heat: "heat", disk: "disk" };
/** A metric's readings: asked again when the next one is due, and the last one every second. */
export const graph = (metric, range, of, then) => {
  let on = true, kept = null, timer = 0;
  const give = () => {
    if (!on || !kept) return;
    const n = LIVE[metric] && ["1h", "24h"].includes(range) ? numbers?.[LIVE[metric]] : null;
    if (n != null) kept.values[kept.values.length - 1] = n;
    then([...kept.values], kept.max);
  };
  const get = async () => {
    try {
      kept = await ask(`/graph?metric=${metric}&range=${range}&of=${encodeURIComponent(of)}`);
      give();
    } catch {
      kept ??= { values: Array(97).fill(null), max: 1 };
      give();
    }
    if (on) timer = setTimeout(() => (document.hidden ? (timer = setTimeout(get, 5000)) : get()), range === "1h" ? 37500 : range === "24h" ? 60000 : 300000);
  };
  get();
  if (LIVE[metric]) drawn.add(give);
  return () => {
    on = false;
    clearTimeout(timer);
    drawn.delete(give);
  };
};

// ------------------------------------------------------------------ the shell
/** A pass opens the shell for as long as Terminal stays unlocked; what comes and goes is the shell's own. */
let pass = null, typed = [];
export const shell = async (proof) => {
  if (proof) pass = (proof.pin ? await act("terminal", {}, proof) : await ask("/open", proof, "/terminal")).pass;
  if (!pass) throw failed("the passkey opens it", { locked: true });
  return new Shell(pass);
};
class Shell {
  constructor(p) {
    this.pass = p;
    this.ready = new Promise((ok) => (this.is = ok));
    // what was typed while the passkey was asked for once more
    this.waits = typed.splice(0);
    this.off = new AbortController();
    // a phone that was put away comes back to a connection that is dead, and says so only after minutes
    let away = 0;
    const back = () => {
      if (document.hidden) return void (away = Date.now());
      if (away && Date.now() - away > 3000) this.again();
      away = 0;
    };
    document.addEventListener("visibilitychange", back, { signal: this.off.signal });
    addEventListener("online", () => this.again(), { signal: this.off.signal });
    this.open();
  }
  /** Connect anew, at once. */
  again() {
    if (this.closed || !this.size) return;
    clearTimeout(this.timer);
    if (this.s) this.s.onclose = this.s.onmessage = this.s.onopen = null;
    this.s?.close();
    this.tries = 1;
    this.open();
  }
  on(to) {
    this.to = to;
    this.kept?.forEach((d) => to.data(d));
    this.kept = null;
  }
  data(d) {
    if (this.to) this.to.data(d);
    else (this.kept ??= []).push(d);
  }
  open() {
    // it says who it is once its size is known, so that the session is drawn once
    if (!this.size) return;
    const s = new WebSocket(`${location.origin.replace(/^http/, "ws")}/terminal/live`);
    s.binaryType = "arraybuffer";
    this.s = s;
    s.onopen = () => {
      this.says({ pass: this.pass, size: this.size });
      this.fresh = !!this.tries;
      this.tries = 0;
      this.to?.state("open");
      this.waits.splice(0).forEach((d) => this.send(d));
      this.is();
    };
    s.onmessage = (e) => {
      if (typeof e.data !== "string") {
        // coming back, the session is drawn whole: what was there before goes
        if (this.fresh) this.to?.anew();
        this.fresh = false;
        return this.data(new Uint8Array(e.data));
      }
      const said = JSON.parse(e.data);
      if (said.ended) this.to?.ended(() => this.says({ new: true }));
      if (said.error) this.failed = said.error;
    };
    s.onclose = (e) => {
      if (this.closed) return;
      if (e.code === 4001) {
        pass = null;
        typed = this.waits;
        return this.to?.locked();
      }
      this.to?.state(this.failed ? `${this.failed[0].toUpperCase()}${this.failed.slice(1)}.` : "The connection was lost. It comes back by itself.");
      this.timer = setTimeout(() => this.open(), Math.min(8000, 400 * 2 ** (this.tries = (this.tries || 0) + 1)));
      this.failed = null;
    };
  }
  says(x) {
    if (this.s?.readyState === 1) this.s.send(JSON.stringify(x));
  }
  send(d) {
    if (this.s?.readyState === 1) this.s.send(new TextEncoder().encode(d));
    else if (!this.closed && this.waits.length < 200) this.waits.push(d);
  }
  resize(cols, rows) {
    this.size = [cols, rows];
    if (!this.s) return this.open();
    this.says({ size: this.size });
  }
  close() {
    this.closed = true;
    this.off.abort();
    clearTimeout(this.timer);
    this.s?.close();
  }
}
