/* The shell of the demo: a few commands answer, on the invented server of world.js. */
import { START } from "./world.js";

const c = (n, t) => `\x1b[${n}m${t}\x1b[0m`;
/** The screen and what was above it, cleared. */
const CLEAR = ["2J", "3J", "H"].map((x) => `\x1b[${x}`).join("");
const PROMPT = `${c(95, "alex")} ${c(94, "~")} ${c("1;95", "❯")} `;
const media = (W) => W.apps.find((a) => a.id === "media"), up = (W) => media(W)?.state !== "down";
const time = (t) => new Date(t * 1000).toTimeString().slice(0, 5);
const since = (W) => (START - W.apps.find((a) => a.id === "photos")?.up_since > 86400 ? "Up 3 days" : "Up a minute");
const day = (t) => `${new Date(t * 1000).getDate()} Dec`;
const ready = (W) => W.apps.filter((a) => a.next && a.updates).map((a) => a.id);
const SAYS = {
  ls: () => `${c(94, "apps  backups  media")}  notes.md`,
  uptime: () => " 09:41:10 up 41 days, load 0.42",
  "systemctl is-active moi": (W) => (W.stopped ? c(91, "inactive") : c(92, "active")),
  "moi status": (W) => W.stopped ? c(91, "moi has stopped") : `${c(92, "Well")}${up(W) ? "" : ", but one app is down: media"}\r\nBackup   ${W.backups.last ? `${time(W.backups.last)}${W.backups.away ? ", also off this server" : ""}` : "none yet"}\r\nUpdates  ${ready(W).length ? `${ready(W).length} ready: ${ready(W).join(", ")}` : "none"}`,
  "docker compose ps": (W) => `NAME       STATUS\r\nphotos     ${c(92, since(W))}\r\nphotos-db  ${c(92, since(W))}\r\nmedia      ${up(W) ? c(92, "Up a minute") : c(91, "Exited (1) 3 minutes ago")}`,
  "df -h /mnt/media": () => "Size  Used  Avail  Use%\r\n3.6T  2.6T  1.1T    71%",
  "moi backup --history": (W) => W.backups.runs.map((r) => `${day(r.at)} ${time(r.at)}  ${(r.size / 1e9).toFixed(1)} GB  ${r.ok === false ? c(91, "failed") : c(92, "well")}`).join("\r\n") || "No backup yet.",
  "moi log": (W) => W.logs.changes.slice(0, 6).map((x) => `${time(x.at)}  ${x.what}`).join("\r\n") || "Nothing has changed yet.",
  "moi apps": (W) => W.apps.map((a) => `${a.name.padEnd(9)}${a.state === "up" ? c(92, "up".padEnd(9)) : c(a.state === "down" ? 91 : 90, a.state.padEnd(9))}${a.address}`).join("\r\n") || "No app has a name yet.",
  "sudo systemctl restart moi": (W) => {
    W.stopped = false;
    return "";
  },
  help: () => "In the demo these answer:\r\nmoi status  moi apps  moi log\r\nmoi backup --history  uptime  ls\r\ndocker compose ps  clear  exit",
};
const BEFORE = ["ls", "uptime", "systemctl is-active moi", "moi status", "docker compose ps", "df -h /mnt/media"];
export class Shell {
  constructor(_, W) {
    Object.assign(this, { W, line: "", old: ["moi status"], back: 0, off: false, at: START });
    this.ready = Promise.resolve();
  }
  on(to) {
    // the server keeps the session: whoever comes back finds it as it was
    const W = this.W, writes = to.data;
    this.to = { ...to, data: (d) => ((W.term = d.includes(CLEAR) ? d.slice(d.lastIndexOf(CLEAR)) : (W.term || "") + d), writes(d)) };
    if (W.term) return writes(W.term);
    this.to.data(`${BEFORE.map((x) => `${PROMPT}${x}\r\n${SAYS[x](this.W)}\r\n\r\n`).join("")}${PROMPT}`);
  }
  resize() {}
  cut(why) {
    this.off = true;
    this.to.state(why || "The connection was lost. It comes back by itself.");
    setTimeout(() => {
      this.off = false;
      this.to.state("open");
    }, 2600);
  }
  close() {
    this.closed = true;
  }
  send(d) {
    if (this.closed || this.off) return;
    if (d === "\r") return this.enter();
    if (d === "\x7f") {
      if (this.line) this.to.data("\b \b");
      this.line = this.line.slice(0, -1);
      return;
    }
    if (d === "\x1b[A") return this.becomes(this.old.at(-1 - this.back++) ?? this.line);
    if (d === "\t") return this.becomes(Object.keys(SAYS).find((x) => x.startsWith(this.line)) ?? this.line);
    if (d === "\x03") {
      this.line = "";
      return this.to.data(`^C\r\n${PROMPT}`);
    }
    if (d < " ") return;
    this.line += d;
    this.to.data(d);
  }
  becomes(line) {
    this.to.data(`\r\x1b[K${PROMPT}${line}`);
    this.line = line;
  }
  enter() {
    const line = this.line.trim();
    this.line = "";
    this.back = 0;
    if (line) this.old.push(line);
    if (line === "clear") return this.to.data(`${CLEAR}${PROMPT}`);
    if (line === "exit") return this.ends();
    const asks = /^moi( --help| -h| help)?$/.test(line) ? "help" : /^(ls|ll)( -\w+)*$/.test(line) ? "ls" : line, first = line.split(" ")[0];
    const says = !line ? "" : (SAYS[asks]?.(this.W) ?? (first === "moi" ? `moi in the demo doesn't know that one. ${c(1, "help")} says what it knows.` : c(91, `${first}: command not found`)));
    this.to.data(`\r\n${says}${says ? "\r\n" : ""}${PROMPT}`);
  }
  ends() {
    this.to.data("\r\n");
    setTimeout(() => this.to.ended(() => this.to.data(`${CLEAR}${c(94, "A new session.")}\r\n${PROMPT}`)), 60);
  }
}
