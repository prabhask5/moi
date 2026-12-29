/* The shell of the demo: a few commands answer, on the invented server of world.js. */
import { START } from "./world.js";

const c = (n, t) => `\x1b[${n}m${t}\x1b[0m`;
/** The screen and what was above it, cleared. */
const CLEAR = ["2J", "3J", "H"].map((x) => `\x1b[${x}`).join("");
const PROMPT = `${c(95, "alex")} ${c(94, "~")} ${c("1;95", "❯")} `;
const up = (W) => W.apps[0].state === "up";
const SAYS = {
  ls: () => `${c(94, "apps  backups  media")}  notes.md`,
  uptime: () => " 09:41:10 up 41 days, load 0.42",
  "systemctl is-active moi": (W) => (W.stopped ? c(91, "inactive") : c(92, "active")),
  "moi status": (W) => W.stopped ? c(91, "moi has stopped") : `${c(92, "Well")}${up(W) ? "" : ", but one app is down: media"}\r\nBackup   03:30, also off this server\r\nUpdates  2 ready: photos, recipes`,
  "docker compose ps": (W) => `NAME       STATUS\r\nphotos     ${c(92, "Up 3 days")}\r\nphotos-db  ${c(92, "Up 3 days")}\r\nmedia      ${up(W) ? c(92, "Up a minute") : c(91, "Exited (1) 3 minutes ago")}`,
  "df -h /mnt/media": () => "Size  Used  Avail  Use%\r\n3.6T  2.6T  1.1T    71%",
  "moi backup": () => `Databases  ${c(92, "done")}\r\nFiles      ${c(92, "done")}\r\nAway       ${c(92, "done")}  84 MB`,
  "moi log": () => "09:22  photos added       Claude, laptop\r\n03:12  notes 1.8 → 1.9    moi",
  "sudo systemctl restart moi": (W) => {
    W.stopped = false;
    return "";
  },
  help: () => "ls  uptime  moi status  moi log  moi backup  docker compose ps  clear  exit",
};
const BEFORE = ["ls", "uptime", "systemctl is-active moi", "moi status", "docker compose ps", "df -h /mnt/media"];
export class Shell {
  constructor(_, W) {
    Object.assign(this, { W, line: "", old: ["moi status"], back: 0, off: false, at: START });
    this.ready = Promise.resolve();
  }
  on(to) {
    this.to = to;
    to.data(`${BEFORE.map((x) => `${PROMPT}${x}\r\n${SAYS[x](this.W)}\r\n\r\n`).join("")}${PROMPT}`);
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
    const says = !line ? "" : (SAYS[line]?.(this.W) ?? c(91, `${line.split(" ")[0]}: command not found`));
    this.to.data(`\r\n${says}${says ? "\r\n" : ""}${PROMPT}`);
  }
  ends() {
    this.to.data("\r\n");
    setTimeout(() => this.to.ended(() => this.to.data(`${CLEAR}${c(94, "A new session.")}\r\n${PROMPT}`)), 60);
  }
}
