#!/usr/bin/env python3
"""A stand-in for cloudflared in the end-to-end tests, which have no Cloudflare edge to reach.

moi downloads it from the fake Cloudflare (fake-cloudflare.py) and checks it as it checks cloudflared:
`MOI_PINNED_CLOUDFLARED` names its address and its SHA-256, and `moi.service`'s unit runs it as it
runs cloudflared:

    cloudflared tunnel --no-autoupdate --metrics HOST:PORT run --token-file FILE

It reads the tunnel's token as systemd hands it over, connects to the fake's edge with the tunnel's
secret, and answers `/ready` on the metrics address with the connections the edge reports, as
cloudflared does: "connected" is what the fake says, for a reason the test controls. Where the edge
does not answer, or the tunnel is gone, it reports none and tries again.

The real cloudflared against the real edge is not tested here: that takes a server with a real
Cloudflare account (scripts/try-cloudflare.sh).
"""
import base64
import json
import sys
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

EDGE = "http://127.0.0.1:8787/edge"
VERSION = "stand-in"

args = sys.argv[1:]
assert args[:2] == ["tunnel", "--no-autoupdate"] and "run" in args, f"not how moi runs cloudflared: {args}"
host, port = args[args.index("--metrics") + 1].rsplit(":", 1)
with open(args[args.index("--token-file") + 1]) as token_file:
    token = json.loads(base64.b64decode(token_file.read().strip()))
TUNNEL, SECRET = token["t"], token["s"]


def edge(body=None):
    """The connections the edge reports for this tunnel; with a body, connecting first."""
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(f"{EDGE}/{TUNNEL}", data=data, method="GET" if data is None else "POST")
    request.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=5) as answer:
            return json.load(answer)["result"]["connections"]
    except (OSError, ValueError, KeyError):
        return 0


def connections():
    """Connected, or connecting again: a fake started anew (after a reboot) has no connections."""
    return edge() or edge({"secret": SECRET, "version": VERSION})


class Ready(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        ready = connections() if self.path == "/ready" else 0
        body = json.dumps({"status": 200 if ready else 503, "readyConnections": ready, "connectorId": "e2e-stand-in"}).encode()
        self.send_response(200 if ready else 503)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


connections()
HTTPServer((host, int(port)), Ready).serve_forever()
