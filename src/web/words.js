/* Times, sizes and counts in words, on the device's own clock. */
const two = (n) => String(n).padStart(2, "0");
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const day = (at) => {
  const d = new Date(at * 1000);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
};
/** 09:41 */
export const clock = (at) => {
  const d = new Date(at * 1000);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};
/** The day of `at` seen from `now`: nothing for today, else yesterday, Tuesday, 3 Dec, 3 Dec 2025. */
export const dayOf = (at, now) => {
  const days = Math.round((day(now) - day(at)) / 86400000), d = new Date(at * 1000);
  return days === 0 ? "" : days === 1 ? "yesterday" : days === -1 ? "tomorrow" : days > 1 && days < 7 ? DAYS[d.getDay()] : `${d.getDate()} ${MONTHS[d.getMonth()]}${days > 300 ? ` ${d.getFullYear()}` : ""}`;
};
/** What is to come: today, 05:30; on Sunday, 05:30 within the week. */
export const soon = (at, now) => {
  const days = Math.round((day(at) - day(now)) / 86400000);
  return days < 2 ? dayAndClock(at, now) : `on ${days < 7 ? DAYS[new Date(at * 1000).getDay()] : dayOf(at, now)}, ${clock(at)}`;
};
/** 09:41 today, else its day. */
export const when = (at, now) => dayOf(at, now) || clock(at);
/** today, 03:30 */
export const dayAndClock = (at, now) => `${dayOf(at, now) || "today"}, ${clock(at)}`;
export const capital = (t) => t.charAt(0).toUpperCase() + t.slice(1);
/** 24 DEC · 09:42, as a stamp has it. */
export const stamped = (at) => {
  const d = new Date(at * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()].toUpperCase()} · ${clock(at)}`;
};
/** 58 min, 3 h 12 min, 6 days: how long until, or since. */
export const span = (s) => {
  s = Math.max(0, Math.floor(s));
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) return `${Math.floor(s / 3600)} h${Math.floor((s % 3600) / 60) ? ` ${Math.floor((s % 3600) / 60)} min` : ""}`;
  return plural(Math.floor(s / 86400), "day", "days");
};
/** The same, one unit only: 3 h. */
export const roughly = (s) => (s < 60 ? `${Math.max(0, Math.floor(s))} s` : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : plural(Math.floor(s / 86400), "day", "days"));
export const plural = (n, one, many) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;
/** 1.2 GB */
export const size = (bytes) => {
  if (bytes == null) return "–";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let n = bytes, i = 0;
  while (n >= 999.5 && i < 4) {
    n /= 1000;
    i++;
  }
  return `${n >= 10 || i < 2 ? Math.round(n) : n.toFixed(1).replace(/\.0$/, "")} ${units[i]}`;
};
/** 31 of 84 MB; 500 MB of 4 TB */
export const sizes = (a, b) => {
  const [n, unit] = size(a).split(" "), of = size(b);
  return `${!a || of.endsWith(` ${unit}`) ? n : `${n} ${unit}`} of ${of}`;
};
/** 99.8 %; what was not all of the time is never 100 %. */
export const share = (f, digits = 1) => {
  if (f == null) return "–";
  const of = (f * 100).toFixed(digits), most = 100 - 10 ** -digits;
  return `${(f < 1 && +of === 100 ? most.toFixed(digits) : of).replace(/\.0+$/, "")} %`;
};
export const count = (n) => (n == null ? "–" : n.toLocaleString("en"));
/** Everything that comes from outside is text, never markup. */
/** Words with an address in them: it goes on the next line whole, and one longer than a line breaks after a dot. */
export const named = (t) => esc(t).replace(/[^\s;]+\.[a-z\d][^\s&]*/gi, (a) => `<span class="nm">${a.replace(/\.(?=[a-z\d])/gi, ".<wbr>")}</span>`);
export const esc = (t) => String(t ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
