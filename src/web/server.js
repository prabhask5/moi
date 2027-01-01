/* Where the app's pages come from: moi on this server. ARCHITECTURE.md § The app (Live, Getting in). The
   state arrives by a stream while the page is looked at; everything else is asked. */
const API = "/api/v1";
let tell = null, stream = null, offset = 0, last = null, numbers = null, beat = 0, timer = 0, tries = 0, since = 0, hiding = 0, wasStopped = false;
export const now = () => Date.now() + offset;
const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const raw = (text) => Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const failed = (message, more) => Object.assign(new Error(message), more);

/** Ask moi. What stands in front of it may want its own sign-in again: the page is loaded anew for that. */
const ask = async (path, body, at = API, method = body === undefined ? "GET" : "POST") => {
  let r;
  try {
    // a phone that was asleep may still hold a connection nothing comes over any more
    r = await fetch(at + path, { signal: AbortSignal.timeout(body === undefined ? 12000 : 25000), method, credentials: "same-origin", redirect: "manual", headers: body === undefined ? {} : { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  } catch {
    throw failed("moi can't be reached", { away: true });
  }
  if (r.type === "opaqueredirect") {
    location.reload();
    return new Promise(() => {});
  }
  let says = null;
  try {
    says = JSON.parse(await r.text());
  } catch {
    throw failed("moi can't be reached", { away: true });
  }
  if (r.ok) return says;
  const { code, message } = says.error || {}, wait = Number(r.headers.get("retry-after"));
  // how long to wait is counted by this device's own clock, whatever the server's says
  throw failed(message || "That did not work.", { code, until: code === "wait" ? Date.now() + wait * 1000 : 0, status: r.status, stopped: code === "stopped", signin: code === "signed_out" });
};
/** What there is at this address, for whoever asks: how the passcode looks, whether there is a passkey, the build. */
export const instance = async () => {
  const is = await ask("/instance");
  offset = is.now * 1000 - Date.now();
  return is;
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
const HEARS = {
  state: (s, { turn }) => tell.take(came(s), turn),
  numbers: (n) => {
    if (n.now) offset = n.now * 1000 - Date.now();
    last = Math.floor(now() / 1000);
    numbers = n;
    tell.reads(n);
    drawn.forEach((g) => g());
  },
  more: (_, { turn }) => tell.moved?.(turn),
  trouble: (words, { of }) => tell.trouble?.(words, of),
};
const open = () => {
  shut();
  clearTimeout(timer);
  const s = (stream = new EventSource(`${API}/live`));
  beat = Date.now();
  s.addEventListener("ready", () => {
    beat = since = Date.now();
    // it was away: the server may have started again, and be another version
    if (tries) tell.here?.();
  });
  s.addEventListener("change", (e) => {
    beat = Date.now();
    const said = JSON.parse(e.data);
    for (const name of said.names) HEARS[name]?.(said[name], said);
  });
  s.onerror = () => stream === s && gone();
};
const shut = () => {
  stream?.close();
  stream = null;
};
/** The stream broke: it is asked why, once at once, then after 1 second and twice as long up to 30. A stream that
 * is refused, or cut as soon as it is there, waits as long, also where everything else is answered. */
const gone = async (now) => {
  shut();
  clearTimeout(timer);
  if (document.hidden || !tell) return;
  if (since && Date.now() - since > 5000) tries = 0;
  since = 0;
  const wait = tries && Math.min(30, 2 ** (tries - 1));
  tries++;
  try {
    const s = await state();
    if (!tell) return;
    if (wasStopped) tell.here?.();
    wasStopped = false;
    tell.take(s);
    // the numbers go on only over a stream that is there
    if (now || !wait) open();
    else timer = setTimeout(open, wait * 1000);
  } catch (e) {
    if (!tell) return;
    if (e.signin) return tell.out();
    if (e.stopped) {
      wasStopped = true;
      tell.stopped();
    } else if (e.away && tries > 1) tell.lost(last);
    timer = setTimeout(gone, Math.max(1, wait) * 1000);
  }
};
export const again = () => {
  since = 0;
  tries = Math.max(1, Math.min(tries, 2));
  return gone(true);
};
// a page nobody looks at is sent nothing after half a minute; one that is looked at again catches up at once
document.addEventListener("visibilitychange", () => {
  if (!tell) return;
  clearTimeout(hiding);
  if (document.hidden) return void (hiding = setTimeout(shut, 30000));
  if (stream && Date.now() - beat < 3000) return;
  again();
});
addEventListener("online", () => tell && again());
// the server says something at least every 20 seconds, its numbers every one: where nothing comes, the way is broken
setInterval(() => stream && !document.hidden && Date.now() - beat > 12000 && gone(), 4000);

// ------------------------------------------------------------------ what the buttons ask
export const act = (what, about, proof) => ask("/act", { what, about, proof });
export const approval = (id) => ask(`/approval/${encodeURIComponent(id)}`);
export const feed = (grant, kind) => ask(`/feed/${encodeURIComponent(grant)}/${kind}`);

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
  const { get } = await ask(purpose === "terminal" ? "/terminal/challenge" : `/challenge?purpose=${encodeURIComponent(purpose)}`);
  return async () => {
    const key = await passkey(() => navigator.credentials.get({ publicKey: { ...get, challenge: raw(get.challenge), allowCredentials: get.allowCredentials.map((c) => ({ ...c, id: raw(c.id) })) } }));
    const r = key.response;
    return { purpose, challenge: get.challenge, credential: { id: key.id, type: key.type, response: { clientDataJSON: b64(r.clientDataJSON), authenticatorData: b64(r.authenticatorData), signature: b64(r.signature) } } };
  };
};
export const signin = (proof) => ask("/signin", proof);
/** Whether this is the passcode: whoever knows it is signed in, as this browser is already. */
export const right = (typed) => signin({ passcode: typed });
export const setup = (code, typed) => ask("/setup", { code, new: typed });
export const passcode = (typed, proof) => ask("/passcode", { new: typed, proof });
export const signout = async (everywhere = false) => {
  shut();
  tell = null;
  clearTimeout(timer);
  await ask("/signout", { everywhere });
};
/** A passkey of this device, beside the passcode, which says that it is you. */
export const key = async (proof) => {
  const { create } = await ask("/challenge?purpose=add");
  const made = await passkey(() => navigator.credentials.create({ publicKey: { ...create, challenge: raw(create.challenge), user: { ...create.user, id: raw(create.user.id) }, excludeCredentials: create.excludeCredentials.map((c) => ({ ...c, id: raw(c.id) })) } }));
  return ask("/passkeys", { proof, challenge: create.challenge, credential: { id: made.id, type: made.type, response: { clientDataJSON: b64(made.response.clientDataJSON), attestationObject: b64(made.response.attestationObject) } } });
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
/** It rings no more, and its push service forgets it. */
export const hush = async () => {
  await ask("/push", undefined, API, "DELETE");
  const worker = await navigator.serviceWorker?.getRegistration();
  await (await worker?.pushManager?.getSubscription())?.unsubscribe().catch(() => {});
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
};
/** Let the chat in, with what was chosen for it, or not: the browser goes back to the chat either way. */
export const grant = async (g, proof) => {
  if (!g) return leads((await ask("/authorize", Object.fromEntries(query()), "/oauth")).go);
  const { go } = await ask("/grant", { proof, form: { ...Object.fromEntries(query()), level: g.level, days: g.days, name: g.name } });
  return { go };
};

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

/** The browser is on its way to another page: until it is there, nothing here is over. */
const leads = (to) => (location.assign(to), new Promise(() => {}));
/** The row in Settings that leads into the demo. */
export const demo = () => leads("/demo");
// ------------------------------------------------------------------ the shell
/** A pass opens the shell for as long as Terminal stays unlocked; what comes and goes is the shell's own. */
let pass = null, typed = [];
export const shell = async () => {
  if (!pass) throw failed("your passcode opens it", { locked: true });
  return new Shell(pass);
};
/** The passcode, or a passkey, gives the pass. */
export const unlock = async (proof) => {
  pass = (proof.passcode ? await act("terminal", {}, proof) : await ask("/terminal/open", proof)).pass;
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
    const s = new WebSocket(`${location.origin.replace(/^http/, "ws")}${API}/terminal/live`);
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
