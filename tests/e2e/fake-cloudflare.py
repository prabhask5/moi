#!/usr/bin/env python3
"""Cloudflare's API as `moi ssh up` uses it, for a machine that has no account: one zone, DNS
records, tunnels with their rules, and Access (an organisation, the one-time PIN, applications,
reusable policies). A write with an empty body is refused as invalid, as the real API refuses it.
State is kept in memory and printed on request (GET /state), so the test can see what moi sent.

    fake-cloudflare.py PORT ACCOUNT ZONE_NAME OWNER_EMAIL [STATE_FILE [CHALLTESTSRV_URL]]

The account starts with moi's policy "Only me (moi)" for OWNER_EMAIL: a run without a terminal has
nobody to ask for the address and reads it from there. With STATE_FILE it starts from what an earlier
run printed (GET /state): a rebuilt server meets the account its old one left. With CHALLTESTSRV_URL
every TXT record is also what Pebble's DNS server answers for its name (the certificate's proof).

It is also the edge the stand-in connector (stand-in-cloudflared.py) connects to, and serves that
stand-in for moi to download and check as it does cloudflared:

    POST /edge/TUNNEL_ID {"secret": …}   a connector with the tunnel's secret connects (4 connections)
    GET  /edge/TUNNEL_ID                 {"connections": n}: what the connector reports as ready
    GET  /downloads/cloudflared          the stand-in, next to this file

A connection is live, not state: a fake started from STATE_FILE has none until a connector connects.
"""
import base64
import json
import os
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

PORT, ACCOUNT, ZONE, EMAIL = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
state = {
    "tunnels": [],
    "records": [],
    "apps": [],
    "policies": [{"id": "policy1", "name": "Only me (moi)", "decision": "allow", "include": [{"email": {"email": EMAIL}}], "session_duration": "720h"}],
    "identity_providers": [{"id": "pin1", "name": "One-time PIN", "type": "onetimepin", "config": {}}],
    "requests": [],
}
count = [1]
if len(sys.argv) > 5 and sys.argv[5]:
    with open(sys.argv[5]) as saved:
        text = saved.read()
    state.update(json.loads(text)["result"])
    for tunnel in state["tunnels"]:
        tunnel.pop("connectors", None)
    # an id is never given twice, as at Cloudflare
    count[0] = max(1000, *(int(n) for n in re.findall(r"(?:[a-z_]|-0+)(\d+)\b", text) if len(n) < 9))
# the secret in every tunnel's token, and so what a connector must show the edge
SECRET = base64.b64encode(bytes(32)).decode()
STAND_IN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "stand-in-cloudflared.py")
CHALLTESTSRV = sys.argv[6] if len(sys.argv) > 6 else ""


def challenge(path, name, value=None):
    """Tell Pebble's DNS server about a TXT record: set or cleared."""
    if not CHALLTESTSRV:
        return
    import urllib.request
    body = {"host": name + "."}
    if value is not None:
        body["value"] = value.strip('"')
    urllib.request.urlopen(urllib.request.Request(CHALLTESTSRV + path, data=json.dumps(body).encode(), method="POST"), timeout=5)


def new_id(kind):
    count[0] += 1
    return f"{kind}{count[0]}"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, status, result=None, error=None):
        body = json.dumps({"success": error is None, "errors": [] if error is None else [{"code": 1000, "message": error}], "result": result}).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def handle_any(self):
        url = urlparse(self.path)
        path, query = url.path.removeprefix("/client/v4"), parse_qs(url.query)
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length)) if length else None
        if path == "/state":
            return self.answer(200, state)
        if path == "/downloads/cloudflared":
            return self.file(STAND_IN)
        if path.startswith("/edge/"):
            return self.edge(path.removeprefix("/edge/"), body)
        question = self.command == "POST" and body == {}
        state["requests"].append(f"{self.command} {path}" + (" {}" if question else ""))
        if not self.headers.get("Authorization", "").startswith("Bearer "):
            return self.answer(401, error="no token")
        if question:
            return self.answer(400, error="a required field is missing")
        parts = [p for p in path.split("/") if p]
        name = query.get("name", [""])[0]
        zone = {"id": "zone1", "name": ZONE, "account": {"id": ACCOUNT}}
        if path == "/user/tokens/verify":
            return self.answer(200, {"status": "active"})
        if path == "/graphql":
            return self.answer(200, {})
        if parts == ["accounts"]:
            return self.answer(200, [{"id": ACCOUNT, "name": "e2e"}])
        if parts == ["zones"]:
            return self.answer(200, [zone] if name in ("", ZONE) else [])
        if parts[:3] == ["zones", "zone1", "dns_records"]:
            return self.records(parts[3:], name, body)
        if parts[:3] == ["accounts", ACCOUNT, "cfd_tunnel"]:
            return self.tunnels(parts[3:], name, body)
        if parts[:3] == ["accounts", ACCOUNT, "access"]:
            return self.access(parts[3:], body)
        self.answer(404, error="no such route")

    def records(self, rest, name, body):
        if not rest:
            if self.command == "POST":
                record = dict(body, id=new_id("record"))
                state["records"].append(record)
                if record.get("type") == "TXT":
                    challenge("/set-txt", record["name"], record.get("content", ""))
                return self.answer(200, record)
            return self.answer(200, [r for r in state["records"] if not name or r["name"] == name])
        found = [r for r in state["records"] if r["id"] == rest[0]]
        if not found:
            return self.answer(404, error="no such record")
        if self.command == "PATCH":
            found[0].update(body)
        if self.command == "DELETE":
            state["records"].remove(found[0])
            if found[0].get("type") == "TXT":
                challenge("/clear-txt", found[0]["name"])
        self.answer(200, found[0])

    def tunnels(self, rest, name, body):
        live = [t for t in state["tunnels"] if not t["deleted_at"]]
        if not rest:
            if self.command == "POST":
                tunnel = {"id": f"00000000-0000-4000-8000-{count[0]:012d}", "name": body["name"], "config_src": body["config_src"], "deleted_at": None, "config": None}
                count[0] += 1
                state["tunnels"].append(tunnel)
                return self.answer(200, tunnel)
            return self.answer(200, [t for t in live if t["name"].startswith(name)])
        found = [t for t in state["tunnels"] if t["id"] == rest[0]]
        if not found:
            return self.answer(404, error="no such tunnel")
        tunnel = found[0]
        if rest[1:] == ["token"]:
            # the shape of a real one: cloudflared reads the account, the tunnel and a secret from it
            token = json.dumps({"a": ACCOUNT, "t": tunnel["id"], "s": SECRET}).encode()
            return self.answer(200, base64.b64encode(token).decode())
        if rest[1:] == ["connections"]:
            return self.answer(200, tunnel.get("connectors", []))
        if rest[1:] == ["configurations"]:
            if self.command == "PUT":
                tunnel["config"] = body["config"]
            return self.answer(200, {"tunnel_id": tunnel["id"], "config": tunnel["config"]})
        if self.command == "DELETE":
            tunnel["deleted_at"] = "2026-01-01T00:00:00Z"
        self.answer(200, tunnel)

    def file(self, path):
        with open(path, "rb") as stand_in:
            data = stand_in.read()
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def edge(self, tunnel_id, body):
        live = [t for t in state["tunnels"] if t["id"] == tunnel_id and not t["deleted_at"]]
        if not live:
            return self.answer(404, error="no such tunnel")
        tunnel = live[0]
        if self.command == "POST":
            if not body or body.get("secret") != SECRET:
                return self.answer(403, error="not this tunnel's secret")
            conns = [{"origin_ip": "127.0.0.1", "colo_name": "E2E", "id": f"conn{n}"} for n in range(4)]
            tunnel["connectors"] = [{"id": "e2e-stand-in", "version": body.get("version", ""), "conns": conns}]
        connections = sum(len(c["conns"]) for c in tunnel.get("connectors", []))
        self.answer(200, {"connections": connections})

    def access(self, rest, body):
        if rest == ["organizations"]:
            return self.answer(200, {"name": "e2e", "auth_domain": "e2e.cloudflareaccess.com"})
        kind = rest[0]
        if kind not in ("apps", "policies", "identity_providers"):
            return self.answer(404, error="no such route")
        things = state[kind]
        if len(rest) == 1:
            if self.command == "POST":
                made = dict(body, id=new_id(kind))
                things.append(made)
                return self.answer(200, made)
            return self.answer(200, things)
        found = [t for t in things if t["id"] == rest[1]]
        if not found:
            return self.answer(404, error="not found")
        if rest[2:] == ["ca"]:
            if self.command == "POST":
                found[0]["ca"] = "ecdsa-sha2-nistp256 AAAAFAKEe2eca open-ssh-ca@cloudflareaccess.org"
            if "ca" not in found[0]:
                return self.answer(404, error="no certificate authority")
            return self.answer(200, {"public_key": found[0]["ca"]})
        if self.command == "PUT":
            found[0].clear()
            found[0].update(body, id=rest[1])
        if self.command == "DELETE":
            things.remove(found[0])
        self.answer(200, found[0])

    do_GET = do_PUT = do_POST = do_DELETE = do_PATCH = handle_any


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
