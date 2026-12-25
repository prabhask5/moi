#!/usr/bin/env python3
"""The terminal in a browser, as sshd sees it: a login with a terminal that is cut off without a word (the
tab is closed or refreshed) and comes back. Run by ssh-client-test.sh: <user> <key> <port>."""
import fcntl
import os
import pty
import re
import select
import signal
import struct
import sys
import termios
import time

user, key, port = sys.argv[1:4]


class Tab:
    def __init__(self, rows=24, columns=80):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            time.sleep(0.2)
            os.environ["TERM"] = "xterm-256color"
            options = ["BatchMode=yes", "StrictHostKeyChecking=no", "UserKnownHostsFile=/dev/null", "LogLevel=ERROR"]
            args = [word for option in options for word in ("-o", option)]
            os.execvp("ssh", ["ssh", "-tt", "-i", key, "-p", port, *args, f"{user}@127.0.0.1"])
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        self.seen = ""

    def size(self, rows, columns):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        os.kill(self.pid, signal.SIGWINCH)

    def type(self, text):
        self.seen = ""
        os.write(self.fd, text.encode())

    def wait(self, pattern, seconds=30):
        end = time.time() + seconds
        while time.time() < end:
            if re.search(pattern, self.seen):
                return self.seen
            if select.select([self.fd], [], [], 0.2)[0]:
                try:
                    self.seen += os.read(self.fd, 65536).decode(errors="replace")
                except OSError:
                    break
        raise SystemExit(f"no {pattern!r} in {self.seen!r}")

    def read(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            if select.select([self.fd], [], [], 0.02)[0]:
                self.seen += os.read(self.fd, 65536).decode(errors="replace")

    def close(self):
        os.kill(self.pid, 9)
        os.waitpid(self.pid, 0)
        os.close(self.fd)


def held(rows, text):
    """What a terminal of so many rows holds after `text`, its lines above the screen first. It knows what moi
    draws with, and what a shell prints."""
    above, screen, row = [], [""] * rows, 0
    for part in re.findall(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b.|\n|[^\x1b\n]+", text):
        if part == "\n":
            if row + 1 < rows:
                row += 1
            else:
                above.append(screen.pop(0))
                screen.append("")
        elif part.startswith("\x1b"):
            if part.endswith("H"):
                row = int(part[2:-1].split(";")[0] or 1) - 1
            elif part == "\x1b[J":
                screen[row:] = [""] * (rows - row)
            elif part == "\x1b[3J":  # words-ok: a terminal's code for "clear"
                above = []
        else:
            screen[row] += part
    return above + screen


tab = Tab()
tab.wait(r"[$#] ")
tab.type("MARK=kept; for i in $(seq 1 3000); do echo line-$i-; done; echo all-$((1 + 1))\r")
seen = tab.wait("all-2")
missing = [n for n in range(1, 3001) if f"line-{n}-" not in seen]
assert not missing, f"lines the browser never got: {missing[:5]} and {len(missing)} in all"
tab.type("(sleep 3; echo while-$((40 + 2))-away) &\r")
tab.wait(r"\[1\]")
tab.close()

time.sleep(5)
tab = Tab(30, 100)
seen = tab.wait("while-42-away")
assert "line-2999-" in seen, "what was above the screen is not there to scroll back to"
tab.type("echo still-$MARK at $(stty size), tmux ${TMUX:-unseen}\r")
tab.wait("still-kept at 30 100, tmux unseen")

other = Tab()
other.wait("still-kept")
tab.wait("went on in another tab")
tab.close()
other.close()

# A page connects with a size it assumes, and says its own while the session is being drawn or after. It has
# that size itself all the time: no line is lost on it, whenever it says so.
tab = Tab()
tab.wait("still-kept")
tab.type("clear; for i in $(seq 1 39); do echo row-$i-; done; echo rows-$((40 + 1))\r")
tab.wait("rows-41")
for late in range(0, 1300, 100):
    tab.close()
    tab = Tab(24, 80)
    tab.read(late / 1000)
    tab.size(45, 120)
    tab.read(2)
    rows = [int(n) for n in re.findall(r"row-(\d+)-", "\n".join(held(45, tab.seen)))]
    assert rows == list(range(1, 40)), f"a size said after {late} ms: {rows}"
tab.close()
print("the browser's session: ok")
