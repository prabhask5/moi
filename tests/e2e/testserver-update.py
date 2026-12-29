#!/usr/bin/env python3
"""moi updates itself on the test server (testserver.toml), as its timer has it do: a release that ends as it starts,
after it gave moi.db a form the one before cannot read, goes back with everything as it was; the next one is
taken, with the daemon, the app and a chat's session on it; and `moi update --release` goes back by hand.

The releases are served from this machine: the good one is the very moi that runs, with a higher number written into
it; the bad one is a script.

    testserver-update.py [a check's name …]
"""
import hashlib
import http.server
import io
import json
import os
import tarfile
import threading

from chat import Chat
from testserver import DB, db, main, moi, phone, server, settled, sh, until

HERE = moi("--version").split()[1]
# as long as the number that is written in the program
GOOD = "9" + HERE[1:]
BAD = "8" + HERE[1:]
CPU = os.uname().machine
P = phone()
CHAT = Chat(P, "read", "update")

SCRIPT = f"""#!/bin/sh
case "$*" in
  --version) echo "moi {BAD} (FAKE)" ;;
  *"config check"*) exit 0 ;;
  *daemon*)
    python3 -c 'import sqlite3; c = sqlite3.connect("{DB}"); c.execute("DELETE FROM mcp_grants"); c.execute("PRAGMA user_version = 999"); c.commit()'
    exit 1 ;;
esac
"""


def program(version):
    if version == BAD:
        return SCRIPT.encode()
    with open("/usr/local/bin/moi", "rb") as f:
        body = f.read()
    # the number is in the program's texts, and its first four letters in the instructions that write or compare it
    return body.replace(HERE[:4].encode(), version[:4].encode())


def archive(version):
    out, body = io.BytesIO(), program(version)
    with tarfile.open(fileobj=out, mode="w:gz", compresslevel=1) as t:
        info = tarfile.TarInfo(f"moi-{version}-{CPU}-unknown-linux-musl/moi")
        info.size, info.mode = len(body), 0o755
        t.addfile(info, io.BytesIO(body))
    return out.getvalue()


NEWEST, MADE = [BAD], {v: archive(v) for v in (HERE, GOOD, BAD)}


class Releases(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/releases/latest":
            self.send_response(302)
            self.send_header("Location", f"http://127.0.0.1:8099/releases/tag/v{NEWEST[-1]}")
            self.send_header("Content-Length", "0")
            return self.end_headers()
        _, _, version, file = self.path.rsplit("/", 3)
        body = MADE.get(version.lstrip("v"))
        if body and file == "SHA256SUMS":
            body = f"{hashlib.sha256(body).hexdigest()}  moi-{version.lstrip('v')}-{CPU}-unknown-linux-musl.tar.gz\n".encode()
        self.send_response(200 if body else 404)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_):
        pass


threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 8099), Releases).serve_forever, daemon=True).start()
os.environ["MOI_RELEASES_URL"] = "http://127.0.0.1:8099/releases"
os.makedirs("/etc/systemd/system/moi-update.service.d", exist_ok=True)
with open("/etc/systemd/system/moi-update.service.d/e2e.conf", "w") as conf:
    conf.write("[Service]\nEnvironment=MOI_RELEASES_URL=http://127.0.0.1:8099/releases\n")
sh("systemctl daemon-reload")

# what an update writes down of itself, and what a daemon that started anew does
APART = (r"/choices: (moi\.(version|schema)|app\.runs|daemon\.\S+) ",)


def night():
    """What the timer starts, to its end."""
    sh("systemctl start moi-update.service", check=False)
    with open("/var/lib/moi/update.json") as f:
        return json.load(f)


def runs(version):
    assert moi("--version").split()[1] == version
    until("the daemon runs", lambda: sh("systemctl is-active moi.service moi-app.service", check=False).split() == ["active", "active"], 60)
    said = json.loads(moi("status --json", check=False))
    assert said["running"] and said["version"] == version, said
    until("the app answers", lambda: P.ask("GET", "/api/v1/state")[0] == 200, 60)
    assert not (said := CHAT.read("status")).error, said.words
    left = [n for n in os.listdir("/usr/local/lib/moi") if n.startswith("moi-")] + [n for n in os.listdir("/var/lib/moi") if "before-update" in n]
    assert not left, left


def monitor():
    found = [m for m in json.loads(moi("monitors list --json", check=False))["monitors"] if m["name"] == "Moi Updates"]
    return found[0]["status"] if found else None


def the_timer_is_there_from_the_start():
    assert sh("systemctl is-enabled moi-update.timer").strip() == "enabled"
    assert "OnCalendar=*-*-* 04:00:00" in sh("cat /etc/systemd/system/moi-update.timer")
    until("its monitor is there", lambda: monitor() is not None, 120)
    moi("update --auto off")
    assert not os.path.exists("/etc/systemd/system/moi-update.timer")
    moi("update --auto on")
    assert sh("systemctl is-enabled moi-update.timer").strip() == "enabled"


def a_release_that_ends_as_it_starts_goes_back():
    before = server()
    said = night()
    assert said["outcome"] == "put-back" and said["refused"] == BAD, said
    runs(HERE)
    assert db("PRAGMA user_version")[0][0] < 999 and db("SELECT count(*) FROM mcp_grants")[0][0] > 0
    assert not (left := settled(before, APART)), left
    until("its monitor is down", lambda: monitor() == "down", 60)
    # the next night leaves it alone, and moi goes on without a break
    pid = sh("systemctl show -p MainPID --value moi.service")
    assert "leave it alone" in night()["message"]
    assert sh("systemctl show -p MainPID --value moi.service") == pid


def the_next_release_is_taken():
    NEWEST.append(GOOD)
    said = night()
    assert said["outcome"] == "updated" and said["refused"] is None, said
    runs(GOOD)
    until("moi log says so", lambda: f"moi updated from {HERE} to {GOOD}" in moi("log -n 20"), 60)
    until("its monitor is up", lambda: monitor() == "up", 60)
    assert f"moi {GOOD} is the newest release" in moi("update")


def and_back_by_hand():
    log = moi("log -n 20")
    assert f"undo: `moi update --release {HERE}`" in log, log
    assert f"moi updated from {GOOD} to {HERE}" in moi(f"update --release {HERE} --yes")
    runs(HERE)


main([the_timer_is_there_from_the_start, a_release_that_ends_as_it_starts_goes_back, the_next_release_is_taken, and_back_by_hand])
sh("rm -r /etc/systemd/system/moi-update.service.d; systemctl daemon-reload")
