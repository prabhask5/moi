#!/usr/bin/env python3
"""moi's app on a real server, used as a phone uses it: a passkey made with the one-time link, the state,
a button, the stream, an app that is let in, and Terminal, whose shell is the server's own (tests/e2e/whole.toml).
The passkey is software: openssl's key, signed as a phone's would be. What it changes it puts back.

    app.py <where moi-app listens> <origin> <the one-time link> [<an app to restart>]
"""
import base64
import hashlib
import json
import os
import re
import socket
import struct
import subprocess
import sys
import tempfile
import time

at, origin, link = sys.argv[1:4]
app = sys.argv[4] if len(sys.argv) > 4 else None
rp = origin.split("://")[1].split(":")[0]
where = (at.split(":")[0], int(at.split(":")[1]))
b64 = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=").decode()
key = os.path.join(tempfile.mkdtemp(), "key.pem")
subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", key], check=True)
point = subprocess.run(["openssl", "ec", "-in", key, "-pubout", "-outform", "DER"], check=True, capture_output=True).stdout[-64:]
me, count, cookie = os.urandom(16), 0, None


def ask(method, path, body=None, headers=None, signed_in=True):
    """One request, as the page sends it: (status, headers, JSON)."""
    data = b"" if body is None else json.dumps(body).encode()
    lines = {"host": rp, "origin": origin, "sec-fetch-site": "same-origin", "connection": "close",
             "content-type": "application/json", "content-length": str(len(data)), **(headers or {})}
    if signed_in and cookie:
        lines["cookie"] = cookie
    s = socket.create_connection(where, 90)
    s.sendall(f"{method} {path} HTTP/1.1\r\n".encode() + "".join(f"{k}: {v}\r\n" for k, v in lines.items()).encode() + b"\r\n" + data)
    out = b""
    while piece := s.recv(65536):
        out += piece
    head, _, text = out.partition(b"\r\n\r\n")
    head = head.decode().split("\r\n")
    named = dict(line.lower().split(": ", 1) if line.lower().startswith("content") else line.split(": ", 1) for line in head[1:])
    try:
        said = json.loads(text)
    except ValueError:
        said = text.decode(errors="replace")
    return int(head[0].split()[1]), {k.lower(): v for k, v in named.items()}, said


def good(answer, status=200):
    assert answer[0] == status, answer
    return answer[2]


# ---- the passkey
def cbor(x):
    def head(major, n):
        return bytes([major << 5 | n]) if n < 24 else bytes([major << 5 | 24, n]) if n < 256 else bytes([major << 5 | 25]) + struct.pack(">H", n)
    if isinstance(x, int):
        return head(0, x) if x >= 0 else head(1, -1 - x)
    if isinstance(x, bytes):
        return head(2, len(x)) + x
    if isinstance(x, str):
        return head(3, len(x)) + x.encode()
    return head(5, len(x)) + b"".join(cbor(k) + cbor(v) for k, v in x.items())


def data(attested):
    out = hashlib.sha256(rp.encode()).digest() + bytes([0x45 if attested else 0x05]) + struct.pack(">I", count)
    if attested:
        cose = cbor({1: 2, 3: -7, -1: 1, -2: point[:32], -3: point[32:]})
        out += bytes(16) + struct.pack(">H", len(me)) + me + cose
    return out


def client(kind, challenge):
    return json.dumps({"type": f"webauthn.{kind}", "challenge": challenge, "origin": origin, "crossOrigin": False}).encode()


def signs(challenge):
    global count
    count += 1
    auth, said = data(False), client("get", challenge)
    proof = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key], input=auth + hashlib.sha256(said).digest(), check=True, capture_output=True).stdout
    return {"id": b64(me), "type": "public-key", "response": {"clientDataJSON": b64(said), "authenticatorData": b64(auth), "signature": b64(proof)}}


def proof(purpose):
    challenge = good(ask("GET", f"/api/webauthn?purpose={purpose.replace(' ', '%20').replace(':', '%3A')}"))["get"]["challenge"]
    return {"purpose": purpose, "challenge": challenge, "credential": signs(challenge)}


def act(what, about, purpose=None):
    return good(ask("POST", "/api/act", {"what": what, "about": about, "proof": proof(purpose) if purpose else None}))


# ---- nobody gets in without it
assert ask("GET", "/api/state")[0] == 401
assert ask("GET", "/")[0] == 200
assert good(ask("GET", "/health"))["ok"] is True
code = link.rstrip("/").split("/")[-1]
purpose = f"setup:{code}"
challenge = good(ask("GET", f"/api/webauthn?purpose=setup%3A{code}"))["create"]["challenge"]
made = {"id": b64(me), "type": "public-key", "response": {
    "clientDataJSON": b64(client("create", challenge)),
    "attestationObject": b64(cbor({"fmt": "none", "attStmt": {}, "authData": data(True)}))}}
answer = ask("POST", "/api/webauthn", {"purpose": purpose, "challenge": challenge, "credential": made})
good(answer)
cookie = answer[1]["set-cookie"].split(";")[0]
again = ask("GET", f"/api/webauthn?purpose=setup%3A{code}")
assert again[0] == 403, ("the link works once", again)

# ---- the state is this server's
state = good(ask("GET", "/api/state"))
print("apps:", ", ".join(f"{a['name']} {a['state']}" for a in state["apps"]))
assert state["pages"] == "all" and state["numbers"]["mem"] > 0
graph = good(ask("GET", "/api/graph?metric=mem&range=24h"))
assert len(graph["values"]) == 97

# ---- the stream
s = socket.create_connection(where, 30)
s.sendall(f"GET /api/live HTTP/1.1\r\nhost: {rp}\r\ncookie: {cookie}\r\n\r\n".encode())
seen, started = b"", time.time()
while b"event: numbers" not in seen:
    seen += s.recv(65536)
assert b"event: state" in seen and time.time() - started < 10
s.close()

# ---- a button, and what it is refused without
for what, about in [("secret show", {"id": state["secrets"]["list"][0]["id"]}), ("undo", {"code": "0000"})]:
    assert ask("POST", "/api/act", {"what": what, "about": about})[0] == 403, what
if app:
    act("monitors mute", {"app": app, "for": "1h"})
    act("monitors mute", {"app": app, "for": "off"})
    act("apps restart", {"app": app})
    for _ in range(60):
        now = next(a for a in good(ask("GET", "/api/state"))["apps"] if a["id"] == app)
        if now["state"] == "up" and not now.get("work"):
            break
        time.sleep(1)
    assert now["state"] == "up", now

# ---- an app of another kind, let in and taken away
verifier = b64(os.urandom(32))
wants = b64(hashlib.sha256(verifier.encode()).digest())
assert len(good(ask("GET", f"/api/pairing?name=e2e&challenge={wants}"))["signs"]) == 6
act("pair", {"id": wants, "yes": True}, f"pair:{wants}")
token = good(ask("POST", "/api/v1/pair", {"verifier": verifier}, signed_in=False))["token"]
bearer = {"authorization": f"Bearer {token}"}
inside = good(ask("GET", "/api/v1/state", headers=bearer, signed_in=False))
assert ask("POST", "/api/v1/act", {"what": "secret show", "about": {"id": "x"}}, headers=bearer, signed_in=False)[0] == 403
act("app remove", {"id": next(a["id"] for a in inside["settings"]["apps"] if a["name"] == "e2e")})
assert ask("GET", "/api/v1/state", headers=bearer, signed_in=False)[0] == 401


# ---- Terminal: the server's own shell, behind the passkey
class Shell:
    def __init__(self, ticket, size=(80, 24)):
        self.s = socket.create_connection(where, 30)
        self.s.sendall((f"GET /terminal/live HTTP/1.1\r\nhost: {rp}\r\norigin: {origin}\r\nconnection: Upgrade\r\nupgrade: websocket\r\n"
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
    challenge = good(ask("GET", "/terminal/challenge", signed_in=False))["get"]["challenge"]
    return good(ask("POST", "/terminal/open", {"purpose": "terminal", "challenge": challenge, "credential": signs(challenge)}, signed_in=False))["pass"]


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
    assert ask("GET", "/api/state")[0] == 502 and ask("GET", "/")[0] == 200
    shell.types("echo still-$((1+1))\r")
    shell.waits(lambda s: "still-2" in s.shown)
    other = Shell(opened())
    other.waits(lambda s: "still-2" in s.shown)
    other.s.close()
    subprocess.run(["systemctl", "start", "moi.service"], check=True)
    for _ in range(60):
        if ask("GET", "/api/state")[0] == 200:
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
good(ask("POST", "/api/signout", {}))
assert ask("GET", "/api/state")[0] == 401
print("moi's app on this server: ok")
