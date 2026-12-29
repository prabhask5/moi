"""A phone in software, for the end-to-end machines: it asks moi's app as its pages do, knows the passcode and
has a passkey (openssl's key, signed as a phone's would be)."""
import base64
import hashlib
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import urllib.request


def b64(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def good(answer, status=200):
    assert answer[0] == status, answer
    return answer[2]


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


PASSCODE = "402711"


class Phone:
    """`at` is where moi-app listens, `origin` the address the pages have. With `file` it is the same phone
    the next time: its key, how often it signed and who it is signed in as are kept there."""

    def __init__(self, at=None, origin=None, file=None):
        self.file = file
        if at is None:
            with open(file) as f:
                kept = json.load(f)
            at, origin, key = kept["at"], kept["origin"], kept["key"]
            self.id, self.count, self.cookie = bytes.fromhex(kept["id"]), kept["count"], kept["cookie"]
        else:
            key = subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout"], check=True, capture_output=True, text=True).stdout
            self.id, self.count, self.cookie = os.urandom(16), 0, None
        self.at, self.origin, self.pem = at, origin, key
        self.rp = origin.split("://")[1].split(":")[0]
        self.where = (at.split(":")[0], int(at.split(":")[1]))
        self.key = os.path.join(tempfile.mkdtemp(), "key.pem")
        with open(self.key, "w") as f:
            f.write(key)
        self.point = subprocess.run(["openssl", "ec", "-in", self.key, "-pubout", "-outform", "DER"], check=True, capture_output=True).stdout[-64:]

    def keep(self):
        if self.file:
            with open(self.file, "w") as f:
                json.dump({"at": self.at, "origin": self.origin, "key": self.pem, "id": self.id.hex(), "count": self.count, "cookie": self.cookie}, f)

    def ask(self, method, path, body=None, headers=None, signed_in=True, limit=90):
        """One request, as the page sends it: (status, headers, JSON)."""
        data = b"" if body is None else body if isinstance(body, bytes) else json.dumps(body).encode()
        lines = {"host": self.rp, "origin": self.origin, "sec-fetch-site": "same-origin", "connection": "close",
                 "content-type": "application/json", "content-length": str(len(data)), **(headers or {})}
        if signed_in and self.cookie:
            lines["cookie"] = self.cookie
        s = socket.create_connection(self.where, limit)
        s.sendall(f"{method} {path} HTTP/1.1\r\n".encode() + "".join(f"{k}: {v}\r\n" for k, v in lines.items()).encode() + b"\r\n" + data)
        out = b""
        while piece := s.recv(65536):
            out += piece
        s.close()
        head, _, text = out.partition(b"\r\n\r\n")
        head = head.decode().split("\r\n")
        named = dict(line.lower().split(": ", 1) if line.lower().startswith("content") else line.split(": ", 1) for line in head[1:])
        try:
            said = json.loads(text)
        except ValueError:
            said = text.decode(errors="replace")
        return int(head[0].split()[1]), {k.lower(): v for k, v in named.items()}, said

    # ---- the passkey

    def data(self, attested):
        out = hashlib.sha256(self.rp.encode()).digest() + bytes([0x45 if attested else 0x05]) + struct.pack(">I", self.count)
        if attested:
            cose = cbor({1: 2, 3: -7, -1: 1, -2: self.point[:32], -3: self.point[32:]})
            out += bytes(16) + struct.pack(">H", len(self.id)) + self.id + cose
        return out

    def client(self, kind, challenge):
        return json.dumps({"type": f"webauthn.{kind}", "challenge": challenge, "origin": self.origin, "crossOrigin": False}).encode()

    def signs(self, challenge):
        # a passkey counts how often it signed, whoever holds the phone: moi refuses one that goes back
        if self.file and os.path.exists(self.file):
            with open(self.file) as f:
                self.count = max(self.count, json.load(f)["count"])
        self.count += 1
        self.keep()
        auth, said = self.data(False), self.client("get", challenge)
        proof = subprocess.run(["openssl", "dgst", "-sha256", "-sign", self.key], input=auth + hashlib.sha256(said).digest(), check=True, capture_output=True).stdout
        return {"id": b64(self.id), "type": "public-key", "response": {"clientDataJSON": b64(said), "authenticatorData": b64(auth), "signature": b64(proof)}}

    def proof(self, purpose):
        challenge = good(self.ask("GET", f"/api/v1/challenge?purpose={purpose.replace(' ', '%20').replace(':', '%3A')}"))["get"]["challenge"]
        return {"purpose": purpose, "challenge": challenge, "credential": self.signs(challenge)}

    def let_in(self, path, body):
        """What signs the phone in: its cookie is the phone's from here on."""
        answer = self.ask("POST", f"/api/v1/{path}", body)
        good(answer)
        if "set-cookie" in answer[1]:
            self.cookie = answer[1]["set-cookie"].split(";")[0]
            self.keep()
        return answer[2]

    def first(self, link):
        """The passcode, chosen with a one-time link, and a passkey beside it."""
        code = link.rstrip("/").split("/")[-1]
        self.let_in("setup", {"code": code, "new": PASSCODE})
        challenge = good(self.ask("GET", "/api/v1/challenge?purpose=add"))["create"]["challenge"]
        made = {"id": b64(self.id), "type": "public-key", "response": {
            "clientDataJSON": b64(self.client("create", challenge)),
            "attestationObject": b64(cbor({"fmt": "none", "attStmt": {}, "authData": self.data(True)}))}}
        good(self.ask("POST", "/api/v1/passkeys", {"challenge": challenge, "credential": made, "proof": {"passcode": PASSCODE}}))
        return code

    def sign_in(self):
        self.let_in("signin", self.proof("signin"))

    def tries(self, what, about, purpose=None):
        """A button of the app, with the passkey's answer made for `purpose`: how it was answered."""
        return self.ask("POST", "/api/v1/act", {"what": what, "about": about, "proof": self.proof(purpose) if purpose else None})

    def act(self, what, about, purpose=None):
        return good(self.tries(what, about, purpose))


def tunnel_leads(name):
    """Where a visitor of `name` arrives on this server: the first rule of the tunnel that takes it, as
    cloudflared reads them from the account. moi's app listens on this machine only and speaks HTTP: a rule
    that hands its name to the reverse proxy leads nobody to it."""
    with urllib.request.urlopen(os.environ["MOI_CF_API_URL"] + "/state", timeout=10) as answer:
        tunnels = json.load(answer)["result"]["tunnels"]
    rules = [rule for tunnel in tunnels if not tunnel["deleted_at"] and tunnel["config"] for rule in tunnel["config"]["ingress"]]
    takes = [rule["service"] for rule in rules if (at := rule.get("hostname", "")) in ("", name) or at.startswith("*.") and name.endswith(at[1:])]
    assert takes and takes[0].startswith("http://"), f"{name} is led to {takes[:1]}, which is not moi's app: {rules}"
    return takes[0].removeprefix("http://")


if __name__ == "__main__":
    print(tunnel_leads(sys.argv[1]))
