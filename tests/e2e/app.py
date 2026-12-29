#!/usr/bin/env python3
"""moi's app on a real server, used as a phone uses it: the passcode chosen with the one-time link, a
passkey, the state, a button, the stream, a token, and Terminal, whose shell is the server's own (tests/e2e/whole.toml).
The phone and its passkey are software (phone.py). What it changes it puts back.

    app.py <where moi-app listens> <origin> <the one-time link> [<an app to restart>]
"""
import json
import os
import re
import socket
import struct
import subprocess
import sys
import time

from phone import PASSCODE, Phone, good

at, origin, link = sys.argv[1:4]
app = sys.argv[4] if len(sys.argv) > 4 else None
phone = Phone(at, origin)
where, rp, ask, signs, act = phone.where, phone.rp, phone.ask, phone.signs, phone.act

# ---- nobody gets in without it
assert ask("GET", "/api/v1/state")[0] == 401
assert ask("GET", "/")[0] == 200
assert good(ask("GET", "/health"))["ok"] is True
code = phone.first(link)
assert ask("GET", f"/api/v1/setup/{code}")[0] == 410 and ask("POST", "/api/v1/setup", {"code": code, "new": "111111"})[0] == 410, "the link works once"

# ---- the state is this server's
state = good(ask("GET", "/api/v1/state"))
print("apps:", ", ".join(f"{a['name']} {a['state']}" for a in state["apps"]))
assert state["pages"] == "all" and state["numbers"]["mem"] > 0
graph = good(ask("GET", "/api/v1/graph?metric=mem&range=24h"))
assert len(graph["values"]) == 97

# ---- the stream
s = socket.create_connection(where, 30)
s.sendall(f"GET /api/v1/live HTTP/1.1\r\nhost: {rp}\r\ncookie: {phone.cookie}\r\n\r\n".encode())
seen, started = b"", time.time()
while b'["numbers"]' not in seen:
    seen += s.recv(65536)
assert b"event: ready" in seen and b'["state"]' in seen and time.time() - started < 10
s.close()

# ---- a button, and what it is refused without
for what, about in [("secret show", {"id": state["secrets"]["list"][0]["id"]}), ("undo", {"code": "0000"})]:
    assert ask("POST", "/api/v1/act", {"what": what, "about": about})[0] == 403, what
if app:
    act("monitors mute", {"app": app, "for": "1h"})
    act("monitors mute", {"app": app, "for": "off"})
    act("apps restart", {"app": app})
    for _ in range(60):
        now = next(a for a in good(ask("GET", "/api/v1/state"))["apps"] if a["id"] == app)
        if now["state"] == "up" and not now.get("work"):
            break
        time.sleep(1)
    assert now["state"] == "up", now

# ---- a token: what an app of another kind has, with nothing but this address
there = good(ask("GET", "/api/v1/instance", signed_in=False))
assert (there["name"], there["api_version"], there["configured"]) == ("moi", 1, True), there
made = good(ask("POST", "/api/v1/act", {"what": "token make", "about": {"name": "e2e"}, "proof": {"passcode": PASSCODE}}))
assert made["token"].startswith("moi_") and made["address"] == origin
bearer = {"authorization": f"Bearer {made['token']}"}
inside = good(ask("GET", "/api/v1/state", headers=bearer, signed_in=False))
said = ask("POST", "/api/v1/act", {"what": "secret show", "about": {"id": "x"}}, headers=bearer, signed_in=False)
assert said[0] == 403 and said[2]["error"]["code"] == "needs_proof", said
act("token stop", {"id": next(t["id"] for t in inside["settings"]["tokens"] if t["name"] == "e2e")})
said = ask("GET", "/api/v1/state", headers=bearer, signed_in=False)
assert said[0] == 401 and said[2]["error"]["code"] == "signed_out", said


# ---- Terminal: the server's own shell, behind the passkey
class Shell:
    def __init__(self, ticket, size=(80, 24)):
        self.s = socket.create_connection(where, 30)
        self.s.sendall((f"GET /api/v1/terminal/live HTTP/1.1\r\nhost: {rp}\r\norigin: {origin}\r\nconnection: Upgrade\r\nupgrade: websocket\r\n"
                        "sec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").encode())
        head = b""
        while not head.endswith(b"\r\n\r\n"):
            head += self.s.recv(1)
        assert head.startswith(b"HTTP/1.1 101"), head
        self.shown, self.said, self.closed = "", [], None
        self.send(1, json.dumps({"pass": ticket, "size": size}).encode())

    def send(self, op, what):
        mask = os.urandom(4)
        size = bytes([0x80 | len(what)]) if len(what) < 126 else bytes([0xFE]) + struct.pack(">H", len(what))
        self.s.sendall(bytes([0x80 | op]) + size + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(what)))

    def exactly(self, n):
        out = b""
        while len(out) < n:
            piece = self.s.recv(n - len(out))
            if not piece:
                raise EOFError
            out += piece
        return out

    def hears(self):
        op, n = self.exactly(2)
        n = struct.unpack(">H", self.exactly(2))[0] if n == 126 else struct.unpack(">Q", self.exactly(8))[0] if n == 127 else n
        what = self.exactly(n)
        if op & 15 == 2:
            self.shown += what.decode(errors="replace")
        elif op & 15 == 1:
            self.said.append(json.loads(what))
        elif op & 15 == 9:
            self.send(10, what)
        elif op & 15 == 8:
            self.closed = struct.unpack(">H", what[:2])[0]

    def waits(self, is_there, seconds=30):
        self.s.settimeout(seconds)
        end = time.time() + seconds
        while not is_there(self):
            assert time.time() < end, (self.shown[-400:], self.said)
            try:
                self.hears()
            except (EOFError, TimeoutError) as e:
                raise SystemExit(f"the shell ended: {e!r}: {self.shown[-400:]!r} {self.said}") from e

    def types(self, what):
        self.send(2, what.encode())


def opened():
    challenge = good(ask("GET", "/api/v1/terminal/challenge", signed_in=False))["get"]["challenge"]
    return good(ask("POST", "/api/v1/terminal/open", {"purpose": "terminal", "challenge": challenge, "credential": signs(challenge)}, signed_in=False))["pass"]


nobody = Shell("FAKEpass")
nobody.waits(lambda s: s.closed)
assert nobody.closed == 4001
ticket = opened()
shell = Shell(ticket)
shell.types("echo user=$(whoami) home=$HOME; mark=kept; (sleep 3; echo went-$((40+2))-on) &\r")
# the answer, not what was typed: a shell may put marks of its own in front of it, and what is typed comes
# back in pieces
who = re.compile(r"user=[\w-]+ home=/[\w./-]*")
shell.waits(lambda s: who.search(s.shown))
print("the shell is", who.search(shell.shown)[0])
# the page is gone without a word; it comes back to the same shell, and nothing in it stopped
shell.s.close()
time.sleep(4)
shell = Shell(ticket, (120, 40))
shell.waits(lambda s: "went-42-on" in s.shown)
shell.types("echo $mark; stty size\r")
shell.waits(lambda s: "kept\r\n" in s.shown and "40 120" in s.shown)
if os.environ.get("MOI_STOPS"):
    # moi stops: the pages say so, and the shell goes on and opens anew
    subprocess.run(["systemctl", "stop", "moi.service"], check=True)
    assert ask("GET", "/api/v1/state")[0] == 503 and ask("GET", "/")[0] == 200
    shell.types("echo still-$((1+1))\r")
    shell.waits(lambda s: "still-2" in s.shown)
    other = Shell(opened())
    other.waits(lambda s: "still-2" in s.shown)
    other.s.close()
    subprocess.run(["systemctl", "start", "moi.service"], check=True)
    for _ in range(60):
        if ask("GET", "/api/v1/state")[0] == 200:
            break
        time.sleep(1)
    # another moi starts its services again; the session in the shell is not one of them
    subprocess.run(["systemctl", "restart", "moi-terminal.service"], check=True)
    shell = Shell(opened())
    shell.waits(lambda s: "still-2" in s.shown)
    for unit in ("moi-app", "moi-terminal"):
        pid = subprocess.run(["systemctl", "show", "-p", "MainPID", "--value", f"{unit}.service"], capture_output=True, text=True, check=True).stdout.strip()
        rss = next(int(l.split()[1]) / 1024 for l in open(f"/proc/{pid}/status") if l.startswith("VmRSS"))
        print(f"{unit}: {rss:.1f} MB")
        assert rss < 20, unit
shell.types("exit\r")
shell.waits(lambda s: {"ended": True} in s.said)
shell.send(1, b'{"new":true}')
shell.shown = ""
shell.types("echo [$mark]\r")
shell.waits(lambda s: "[]" in s.shown.replace("[$mark]", ""))
# nothing of this stays: a shell that runs is its user's, and moi leaves it, on `moi uninstall` too
shell.types("exit\r")
shell.waits(lambda s: s.said.count({"ended": True}) == 2)
shell.s.close()
good(ask("POST", "/api/v1/signout", {}))
assert ask("GET", "/api/v1/state")[0] == 401
print("moi's app on this server: ok")
