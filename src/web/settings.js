/* Settings: a list of pages, and each of them. ARCHITECTURE.md § The app (Settings). */
import { GHOST, button, card, dot, gap, h2, icon, list, one, row, series, small, toggle } from "./parts.js";
import { capital, clock, dayOf, esc, plural, roughly, when } from "./words.js";

const NEXT = '<svg class="next" viewBox="0 0 24 24" aria-hidden="true"><path d="M9 5l7 7-7 7"/></svg>';
const COPY = '<svg class="copy" viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 5.5V5a1.5 1.5 0 0 0-1.5-1.500H5A1.500 1.500 0 0 0 3.500 5v9.500A1.500 1.500 0 0 0 5 16h.5"/></svg>';
const BACK = ["/settings", "Settings"];
const SOON = [[0, "At once"], [60, "One minute"], [300, "Five minutes"], [3600, "One hour"]];
const words = (s) => (SOON.find(([k]) => k === s)?.[1] || "Five minutes").toLowerCase();
/** A row that opens a page. */
const leads = (title, line, go) => `<button class="card row r lead" data-k="to-${go.replace(/\W/g, "-")}" data-go="${go}"><span class="grow"><b>${title}</b><span class="quiet small">${line}</span></span>${NEXT}</button>`;
/** "Last seen 4 minutes ago". */
const seen = (at, now) => (now - at < 90 ? "just now" : now - at < 86400 && !dayOf(at, now) ? (now - at < 3600 ? `${plural(Math.round((now - at) / 60), "minute", "minutes")} ago` : `at ${clock(at)}`) : when(at, now));
const column = (v) => ({ ...v, column: true });

/** A token as it is told from others: how it begins, where moi wrote that down, and when it was used. */
const lastly = (t, now) => {
  const used = t.last ? `used ${seen(t.last, now)}` : "never used";
  return t.starts ? `${esc(t.starts)}…, ${used}` : capital(used);
};
export const settings = ({ D, ui, now, wide }) => {
  const s = D.settings, all = D.pages !== "mcp", here = wide ? "computer" : "phone", others = s.devices.filter((d) => !d.here).length;
  const link = openLink(s, now);
  return column({
    art: series([["bell", "b"], ["key", "c"], ["lock", "a"]], wide ? 104 : 110),
    title: "Settings",
    body: list(
      row("", "Night", `Follows your ${here} unless you change it.`, toggle(ui.night(), "night", "Night"), { key: "night" }),
      leads("Notifications", all && s.rings_down ? "Something is down, a session asks you" : "A session asks you", "/settings/notifications"),
      row("", "Lock", ui.after == null ? "Asks for your passcode when you come back." : ui.after === 0 ? "Asks for your passcode at once." : `Asks for your passcode after ${words(ui.after)} away.`, toggle(ui.after != null, "lock", "Lock"), { key: "lock" }),
      leads("Passcode", "Change it, passkeys, and how soon it asks", "/settings/passcode"),
      leads("Devices", others ? `This one and ${plural(others, "other", "others")}` : "Only this one", "/settings/devices"),
      leads("API tokens", s.tokens.length ? `${s.tokens.length} in use` : "None yet", "/settings/tokens"),
      leads("Apps you let in", D.mcp.grants.length ? esc([...new Set(D.mcp.grants.map((g) => g.name.split(",")[0]))].join(" and ")) : "Claude and ChatGPT, when you add them", "/mcp-sessions"),
      all && leads("Context link", link ? `Open, ends in ${roughly(link.until - now)}` : "Closed", "/settings/links"),
      s.demo && row("", "Demo mode", "Invented things, to show somebody.", button("Open", { do: "demo" }), { key: "demo" }),
      leads("About", `moi ${esc(s.version)}`, "/settings/about"),
    ),
    back: [D.pages === "mcp" ? "/mcp-sessions" : "/", "moi"],
    right: "",
    tab: "",
  });
};
export const passcode = ({ D, ui, now }) => {
  const s = D.settings, has = !!s.passcode, name = (k) => esc(k.name);
  const soon = `<span class="pull"><select data-pick="soon" aria-label="Ask for it">${[[null, "Never"], ...SOON].map(([k, t]) => `<option value="${k}"${(ui.after ?? null) === k ? " selected" : ""}>${t}</option>`).join("")}</select>${NEXT}</span>`;
  return column({
    title: "Passcode",
    sub: has ? "It opens moi on every device." : "You have none yet: a passkey lets you in.",
    body: `${list(leads(has ? "Change it" : "Choose one", has ? "6 to 12 digits. It asks for the one you have first." : "6 to 12 digits. Then moi opens on every device.", "/settings/passcode/new"), row("", "Ask for it", "When you come back after", soon, { key: "soon" }))}${h2("Passkeys")}${list(s.passkeys.map((k) => row("", name(k), `Added ${seen(k.made, now)}, ${k.used ? `used ${seen(k.used, now)}` : "not used yet"}`, has || s.passkeys.length > 1 ? button("Remove", { do: "passkey:remove", on: k.id }) : "", { key: `key-${k.id}` })))}<div class="over">${button(`<span class="plus">+</span>Add a passkey`, { b: 1, do: "passkey:add" })}</div><p class="quiet small over">Face ID, Touch ID or a security key.${has ? " A passkey is optional: the passcode always works too." : ""}</p><p class="quiet small over">${has ? "Forgotten your passcode?" : "No way in any more?"} Run <span class="mono">moi app passcode</span> on the server for a new link.</p>`,
    back: BACK,
    right: "",
  });
};
export const devices = ({ D, now }) =>
  column({
    title: "Devices",
    body: `${list(D.settings.devices.map((d) => row("", esc(d.name), d.here ? "Here now" : d.last ? `Last seen ${seen(d.last, now)}` : "Not seen yet", d.here ? '<b class="here">This one</b>' : button("Sign out", { do: "device:out", on: d.id }), { key: `device-${d.id}` })))}<div class="two apart">${button("Sign out here", { b: 1, do: "signout" })}${button("Sign out everywhere", { b: 1, do: "signout:all" })}</div><p class="quiet small over">Tokens go on working. Stop them under API tokens.</p>`,
    back: BACK,
    right: "",
  });
const field = (label, value, what) => `<b class="small label">${label}</b><button class="field mono copies" data-do="copy" data-on="${what}" aria-label="Copy the ${label.toLowerCase()}"><span>${esc(value)}</span>${COPY}</button>`;
export const tokens = ({ D, ui, now }) => {
  const made = ui.token;
  return column({
    title: "API tokens",
    sub: "For your iPhone app or a script. Whoever has one can do what you can do in the app. Risky actions still ask for your passcode.",
    body: `${made ? card(`<b>For ${/^the /i.test(made.name) ? esc(made.name.replace(/^T/, "t")) : `“${esc(made.name)}”`}</b><p class="quiet small under">Type both into the app once. The token is shown only now.</p>${field("Address", made.address, "address")}${field("Token", made.token, "token")}`, "pad made", { key: "made" }) + gap : ""}${list(D.settings.tokens.map((t) => row("", esc(t.name), lastly(t, now), button("Stop it", { do: "token:stop", on: t.id }), { key: `token-${t.id}` })))}<div class="over"><label class="label" for="new-token">What is the new one for?</label><input class="field" id="new-token" name="token" placeholder="iPhone app" maxlength="60" autocomplete="off" enterkeyhint="done">${button("Make a token", { b: 1, k: 1, do: "token:make" })}</div>`,
    back: BACK,
    right: "",
  });
};
export const notifications = ({ D, now }) => {
  const s = D.settings, all = D.pages !== "mcp", mine = s.ringing.find((d) => d.here), others = s.ringing.filter((d) => !d.here);
  const device = (d) => row(dot(d.rings ? "up" : "off"), esc(d.name), d.last ? `last push ${when(d.last, now)}` : "no push yet", button("Test", { do: "push:test", on: d.id }), { key: `ring-${d.id}` });
  return column({
    title: "Notifications",
    body: `${list(row("", "On this device", s.here_rings ? "also while moi is closed" : "off: nothing rings here", toggle(s.here_rings, s.here_rings ? "push:off" : "push:on", "Notifications on this device"), { key: "here" }), s.here_rings && mine && row("", "Send a test", "it comes in a moment", button("Send", { do: "push:test", on: mine.id }), { key: `ring-${mine.id}` }))}${h2("What rings")}${list(all && row("", "Something is down", s.here_rings ? "and when it is up again" : "and when it is up again, once this device rings", s.here_rings ? toggle(s.rings_down, "push:down", "Something is down") : "", { key: "down" }), row("", "A session asks you", s.here_rings ? "always rings" : "once this device rings", "", { key: "asks" }))}${others.length ? h2("Other devices that ring") + list(others.map(device)) : ""}`,
    back: BACK,
    right: "",
  });
};
const left = (s) => (s < 5400 ? plural(Math.max(1, Math.round(s / 60)), "more minute", "more minutes") : `${roughly(s)} more`);
const times = (n) => (n ? `opened ${n === 1 ? "once" : n === 2 ? "twice" : `${n} times`}` : "not opened yet");
/** The one link, where it is open now. */
const openLink = (s, now) => (s.link?.until > now ? s.link : null);
export const links = ({ D, now }) => {
  const l = D.settings.link, open = openLink(D.settings, now);
  const state = open
    ? row(small("tunnel", "c"), `Open for ${left(open.until - now)}`, `copied at ${clock(open.made)} · ${times(open.read)}`, button("End it", { do: "link:revoke", on: open.id }), { key: "link" })
    : row(small("tunnel", GHOST), "Closed", l?.until ? `last open until ${when(l.until, now)}` : "not copied yet", "", { key: "link" });
  return column({
    title: "Context link",
    sub: "Shows a chat what this server is, for an hour, and nothing secret. The address stays the same, and its ending is new each time, so that a chat opens it anew.",
    body: `${list(state)}${l ? `<div class="field mono over" data-k="address">${esc(l.address).replace("/context/", "/context/<wbr>")}</div>` : ""}<div class="over">${button(`${icon("link")}${open ? "Copy it again" : "Open it and copy"}`, { b: 1, k: 1, do: "link" })}</div><p class="quiet small over">Copying it puts today's description there, and starts the hour anew.</p>${l ? h2("Given it to somebody by mistake?") + card(`<b>Make a new address</b><p class="quiet small under">The one above never shows anything again, wherever it was pasted.</p>${button("New address", { red: 1, do: "link:new" })}`) : ""}`,
    back: BACK,
    right: "",
  });
};
export const about = ({ D, wide }) =>
  column({
    art: one("tag", "c", wide ? 150 : 170, { cell: 4.4, fit: 1.02 }),
    title: "moi",
    sub: `Version ${esc(D.settings.version)}, on ${esc(D.host || "your server")}.`,
    body: `${list([["The API", "For a script or an app of your own", "/api/v1/openapi.json"], ["The source", "github.com/prabhask5/moi", "https://github.com/prabhask5/moi"]].map(([t, s, to]) => `<a class="card row r lead" href="${to}" target="_blank" rel="noopener"><span class="grow"><b>${t}</b><span class="quiet small">${s}</span></span>${NEXT}</a>`))}`,
    back: BACK,
    right: "",
  });
export { capital };
