#!/usr/bin/env python3
"""Stands in for cloudflared's connector on the server in ssh-client-test.sh, where there is no
Cloudflare to connect to: `service install TOKEN` writes and starts cloudflared.service the way the
real one does, `tunnel run` answers /ready on TUNNEL_METRICS with one edge connection, `service
uninstall` takes the unit away. Anything else is handed to the real cloudflared.
"""
import json
import os
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

UNIT = "/etc/systemd/system/cloudflared.service"
REAL = "/usr/bin/cloudflared"
args = sys.argv[1:]


class Ready(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        body = json.dumps({"status": 200, "readyConnections": 1, "connectorId": "FAKEconnector"}).encode()
        self.send_response(200 if self.path == "/ready" else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if args[:2] == ["service", "install"]:
    me = os.path.realpath(__file__)
    with open(UNIT, "w") as unit:
        unit.write(
            "[Unit]\nDescription=cloudflared (stand-in)\n\n[Service]\n"
            f"ExecStart={me} --no-autoupdate tunnel run --token {args[2]}\nRestart=on-failure\n\n"
            "[Install]\nWantedBy=multi-user.target\n"
        )
    subprocess.run(["systemctl", "daemon-reload"], check=True)
    subprocess.run(["systemctl", "enable", "--now", "cloudflared.service"], check=True)
elif args[:2] == ["service", "uninstall"]:
    subprocess.run(["systemctl", "disable", "--now", "cloudflared.service"], check=False)
    if os.path.exists(UNIT):
        os.remove(UNIT)
    subprocess.run(["systemctl", "daemon-reload"], check=True)
elif "run" in args:
    address, port = os.environ.get("TUNNEL_METRICS", "127.0.0.1:20241").rsplit(":", 1)
    HTTPServer((address, int(port)), Ready).serve_forever()
else:
    os.execv(REAL, [REAL, *args])
