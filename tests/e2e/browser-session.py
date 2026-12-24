#!/usr/bin/env python3
"""The terminal in a browser, as sshd sees it: a login with a terminal that is cut off without a word (the
tab is closed or refreshed) and comes back. Run by ssh-client-test.sh: <user> <key> <port>."""
import fcntl
import os
import pty
import re
import select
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

    def close(self):
        os.kill(self.pid, 9)
        os.waitpid(self.pid, 0)
        os.close(self.fd)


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
tab.type("echo still-$MARK; stty size; echo tmux-${TMUX:-unseen}\r")
tab.wait(r"still-kept\r\n30 100\r\ntmux-unseen")

other = Tab()
other.wait("still-kept")
tab.wait("went on in another tab")
tab.close()
other.close()
print("the browser's session: ok")
