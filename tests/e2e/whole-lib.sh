# shellcheck shell=bash
# What the scripts of the whole run share (tests/e2e/whole.toml): the services
# moi talks to outside the server, faked on the machine itself, and the user's own apps.
#
#   fake Cloudflare  127.0.0.1:8787 (tests/e2e/fake-cloudflare.py): one zone, moi-e2e.test, and the
#                    edge the connector connects to
#   the connector    tests/e2e/stand-in-cloudflared.py in cloudflared's place: moi downloads it from
#                    the fake and checks it as it checks cloudflared (MOI_PINNED_CLOUDFLARED), and it
#                    reports the connections the fake's edge says it has. The real cloudflared against
#                    the real edge is not tested here: that takes a real account (scripts/try-cloudflare.sh).
#   Mailpit          on the shared network as `mailpit`, its API on 127.0.0.1:8025
#
# Each fake is started with `--restart unless-stopped`, outside any Compose project: it ran on the old
# server, so `moi verify` holds the rebuilt one to it, and the rebuilt one starts its own.

account=FAKEaccount0000000000000000000001
zone=moi-e2e.test
owner_email=owner@moi-e2e.test
export MOI_CF_API_URL=http://127.0.0.1:8787/client/v4
MOI_PINNED_CLOUDFLARED="http://127.0.0.1:8787/downloads/cloudflared $(sha256sum /root/stand-in-cloudflared.py | cut -d' ' -f1)"
export MOI_PINNED_CLOUDFLARED

# the daemon talks to the same fakes as the commands
fakes_for_the_daemon() {
  mkdir -p /etc/systemd/system/moi.service.d
  printf '[Service]\nEnvironment=MOI_CF_API_URL=%s\nEnvironment="MOI_PINNED_CLOUDFLARED=%s"\n' \
    "$MOI_CF_API_URL" "$MOI_PINNED_CLOUDFLARED" > /etc/systemd/system/moi.service.d/e2e.conf
  systemctl daemon-reload
}

# start_cloudflare [state file]
start_cloudflare() {
  nohup python3 /root/fake-cloudflare.py 8787 "$account" "$zone" "$owner_email" "${1:-}" > /root/fake-cloudflare.log 2>&1 &
  for _ in $(seq 20); do curl -fsS "$MOI_CF_API_URL/state" > /dev/null && return; sleep 1; done
  cat /root/fake-cloudflare.log
  return 1
}

cloudflare_state() {
  curl -fsS "$MOI_CF_API_URL/state"
}

# the shared network, and the mail server on it
start_fakes() {
  docker network inspect web > /dev/null 2>&1 || docker network create web
  # on a rebuilt server the restore already brought them back, as the old server ran them
  docker inspect mailpit > /dev/null 2>&1 || docker run -d --name mailpit --restart unless-stopped --network web \
    -p 127.0.0.1:8025:8025 -e MP_SMTP_AUTH_ACCEPT_ANY=1 -e MP_SMTP_AUTH_ALLOW_INSECURE=1 axllent/mailpit:v1.21
  docker start mailpit > /dev/null
  for _ in $(seq 60); do curl -fsS -o /dev/null http://127.0.0.1:8025/api/v1/messages && return; sleep 2; done
  return 1
}

# A DNS question to a server, by UDP, without a resolver package (its name differs on every system).
ask_dns() {
  python3 - "$1" "$2" <<'PY'
import socket, struct, sys
name, server = sys.argv[1], sys.argv[2]
query = struct.pack(">HHHHHH", 0x1234, 0x0100, 1, 0, 0, 0)
query += b"".join(bytes([len(p)]) + p.encode() for p in name.split(".")) + b"\0" + struct.pack(">HH", 1, 1)
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.settimeout(5)
sock.sendto(query, (server, 53))
answer = sock.recv(512)
count = struct.unpack(">H", answer[6:8])[0]
if count == 0:
    sys.exit(f"{server} has no address for {name}")
print(".".join(str(b) for b in answer[-4:]))
PY
}

# What the screen looks like on a terminal of this width, as an owner sees it at login.
screen_at() {
  script -qec "stty cols $1 rows 60; moi" /dev/null | sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g' | tr -d '\r'
}

# The user's own record at Cloudflare, made before moi came.
owners_record() {
  curl -fsS -X POST -H 'Authorization: Bearer FAKEowner' -H 'Content-Type: application/json' \
    -d '{"type": "A", "name": "www.moi-e2e.test", "content": "192.0.2.80", "proxied": false, "ttl": 1}' \
    "$MOI_CF_API_URL/zones/zone1/dns_records" > /dev/null
}

# moi's app used as a phone uses it, on a passkey made with a new one-time link. moi stops on the way, and
# its services start again; the shell goes on.
use_the_app() {
  systemctl is-active moi-app.service moi-terminal.socket
  local listen
  listen=$(sed -n 's/^ExecStart=.* app serve --listen //p' /etc/systemd/system/moi-app.service)
  for _ in $(seq 30); do curl -fsS "http://$listen/health" > /dev/null && break; sleep 1; done
  MOI_STOPS=1 python3 /root/app.py "$listen" "https://moi.$zone" "$(moi mcp passkey | grep -o 'https://.*/setup/.*')" notes
  # the demo is open to everybody while it is on, and nothing of it is left afterwards
  moi app demo on
  curl -fsS "http://$listen/demo/start" | grep -q 'Open the demo'
  demo_is_open() { cloudflare_state | python3 -c 'import json, sys; sys.exit("/demo" not in str(json.load(sys.stdin)["result"]["apps"]))'; }
  demo_is_open
  moi app demo off
  if demo_is_open; then echo "the demo's path is still open" >&2; return 1; fi
  # the shell is a person's own, never moi-app's; moi-app has no root and cannot read what moi keeps
  test "$(stat -c '%U' "/proc/$(systemctl show -p MainPID --value moi-app.service)")" = moi-app
  if runuser -u moi-app -- test -r /etc/moi/secrets.toml; then echo "moi-app reads the secrets" >&2; return 1; fi
}

# What the user's apps are, to compare before and after moi goes.
owners() {
  docker ps --format '{{.Names}} {{.Image}}' | grep -E '^(traefik|notes|mailpit) ' | sort
  sha256sum /opt/services/owner/compose.yaml
  cloudflare_state | python3 -c 'import json, sys; print(sorted((r["name"], r["content"]) for r in json.load(sys.stdin)["result"]["records"] if r["name"] == "www.moi-e2e.test"))'
}

# `moi verify`, every line of it: the connector is the stand-in, connected through the fake's edge.
# Where a line fails, what a service that does not run says of itself.
verify_whole() {
  if moi verify | tee /root/verify.txt; then return 0; fi
  moi cloudflare status || true
  # what a service that does not run says of itself
  sed -n 's/^✗ services running: //p' /root/verify.txt | tr ' ' '\n' | while read -r unit; do
    [ -n "$unit" ] || continue
    systemctl status "$unit" --no-pager 2>&1 | head -n 15 || true
    journalctl -u "$unit" -b --no-pager 2>&1 | tail -n 30 || true
  done
  return 1
}
