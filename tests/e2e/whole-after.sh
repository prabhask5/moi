#!/usr/bin/env bash
# After the reboot of the rebuilt machine (tests/e2e/whole.toml): every piece came back by itself and
# Cloudflare has no second of anything; then `moi uninstall` with every question answered "remove",
# and nothing of moi's is left while everything of the user's is as it was. Runs as root inside the
# throwaway VM.
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
# shellcheck source=tests/e2e/whole-lib.sh
. /root/whole-lib.sh

start_cloudflare /root/cf-state-now.json
# the daemon looked at Cloudflare at boot, before the fake above ran: a look that found no way there is
# tried again a minute later, and the verification wants the look after that
for _ in $(seq 30); do
  moi status --json | python3 -c 'import json, sys; jobs = {j["name"]: j for j in json.load(sys.stdin)["jobs"]}; sys.exit(0 if (jobs.get("cloudflare", {}).get("last") or {}).get("status") == "ok" else 1)' && break
  sleep 5
done
versions
verify_whole
systemctl is-active moi.service
# what the verification lets be, because it still starts ten minutes after a reboot at most, is waited for
for container in uptime-kuma moi-adguard homepage beszel traefik notes; do
  for _ in $(seq 84); do
    [ "$(docker inspect -f '{{.State.Running}}' "$container" 2> /dev/null)" = true ] && break
    sleep 5
  done
  test "$(docker inspect -f '{{.State.Running}}' "$container")" = true
done
systemctl is-active moi-metrics-agent.service
test -e /etc/profile.d/moi.sh
address=$(ip -4 route get 192.0.2.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')
# the app came back with its services, at the same name, and lets a new passkey in
use_the_app
# the names at home lead to this machine's address, not to the old one's
for _ in $(seq 60); do
  [ "$(ask_dns notes.home "$address" 2> /dev/null)" = "$address" ] && break
  sleep 5
done
if [ "$(ask_dns notes.home "$address")" != "$address" ]; then
  echo "notes.home does not lead to $address: what the daemon did about the house" >&2
  journalctl -t moi -b --no-pager | grep -iE 'house|adguard|rewrite' | tail -n 40 || true
  moi status || true
  grep -A 12 'rewrites:' /opt/services/adguard/conf/AdGuardHome.yaml || true
  grep 'SQLite database' /root/restore.txt || true
  ls -la /var/lib/moi/moi.db* || true
  exit 1
fi
curl -fsS -H 'Host: notes.home' http://127.0.0.1/ | grep 'Welcome to nginx' >/dev/null
# Cloudflare: what the old server made is used again, never made a second time
python3 - /root/cf-state-old.json <<'PY'
import json, sys, urllib.request
old = json.load(open(sys.argv[1]))["result"]
now = json.load(urllib.request.urlopen("http://127.0.0.1:8787/client/v4/state"))["result"]
for kind in ("records", "apps", "policies"):
    assert len(now[kind]) == len(old[kind]), f"{kind}: {len(old[kind])} before, {len(now[kind])} now"
live = lambda state: [t for t in state["tunnels"] if not t["deleted_at"]]
assert len(live(now)) == len(live(old)), f"tunnels: {live(old)} before, {live(now)} now"
PY
screen_at 76 | tee /root/screen-76-rebuilt.txt
owners > /root/owners-before.txt

# ---- moi goes, and everything it made with it
started=$SECONDS
python3 /root/whole-uninstall.py | tee /root/uninstall.txt
echo "moi uninstall took $((SECONDS - started)) s"
grep -q 'Nothing moi did not make was touched.' /root/uninstall.txt
if grep -q 'NOT removed' /root/uninstall.txt; then echo "something of moi's could not be removed" >&2; exit 1; fi

# nothing of moi's
for container in uptime-kuma moi-adguard homepage beszel; do
  if docker inspect "$container" > /dev/null 2>&1; then echo "$container is still there" >&2; exit 1; fi
done
for path in /opt/services/uptime-kuma /opt/services/adguard /opt/services/homepage /opt/services/beszel \
  /etc/systemd/system/moi.service /etc/systemd/system/moi-metrics-agent.service /etc/profile.d/moi.sh \
  /etc/systemd/system/moi-app.service /etc/systemd/system/moi-terminal.socket /etc/systemd/system/moi-terminal.service /var/lib/moi-terminal /run/moi-terminal \
  /etc/systemd/resolved.conf.d/moi.conf /var/lib/moi /run/moi; do
  if [ -e "$path" ]; then echo "$path is still there" >&2; exit 1; fi
done
if getent passwd moi-app; then echo "the user moi-app is still there" >&2; exit 1; fi
for file in /opt/services/owner/dynamic/*moi*; do
  if [ -e "$file" ]; then echo "moi's routes are still in Traefik: $file" >&2; exit 1; fi
done
if systemctl list-units --all --no-legend 'moi*' | grep . >/dev/null; then systemctl list-units --all 'moi*'; exit 1; fi
cloudflare_state | python3 -c '
import json, sys
state = json.load(sys.stdin)["result"]
left = [r["name"] for r in state["records"] if r["name"] != "www.moi-e2e.test"]
assert not left, f"records left at Cloudflare: {left}"
assert not [t for t in state["tunnels"] if not t["deleted_at"]], "a tunnel is left"
apps = state["apps"]
assert not apps, f"Access applications left: {apps}"
'
# systemd-resolved listens on port 53 again
for _ in $(seq 10); do ss -lnu | grep '127.0.0.53%lo:53\|127.0.0.53:53' >/dev/null && break; sleep 2; done
ss -lnu | grep '127.0.0.53' >/dev/null

# … and everything of the user's as it was
rm -rf /etc/systemd/system/moi.service.d
owners > /root/owners-after.txt
diff /root/owners-before.txt /root/owners-after.txt
test -e /etc/moi/moi.toml
echo "the whole: made, rebuilt, rebooted, verified, and removed again"
