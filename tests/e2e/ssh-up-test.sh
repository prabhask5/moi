#!/usr/bin/env bash
# `moi ssh up` on a real machine, as far as it can go without a Cloudflare account: cloudflared is
# downloaded from Cloudflare's real release and checked against the checksum in moi's source, and
# real systemd runs it as moi-tunnel.service, under a user of its own, with the tunnel's secret as a
# credential. Cloudflare's API is tests/e2e/fake-cloudflare.py; the tunnel is not a real one, so the
# connector cannot connect — and that is where the run must stop, with nothing leading to it: no
# sign-in, no rule, no record. Runs as root inside the throwaway VM (tests/e2e/restore.toml).
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh

account=FAKEaccount0000000000000000000001
python3 /root/fake-cloudflare.py 8787 "$account" moi-e2e.test owner@moi-e2e.test > /root/fake-cloudflare.log 2>&1 &
for _ in $(seq 20); do curl -fsS http://127.0.0.1:8787/client/v4/state >/dev/null && break; sleep 1; done

printf 'cloudflare_api_token = "FAKEe2eapitoken"\n' >> /etc/moi/secrets.toml
# the daemon and the commands talk to the fake
export MOI_CF_API_URL=http://127.0.0.1:8787/client/v4
config_before=$(sha256sum /etc/moi/moi.toml)

moi ssh up --hostname ssh.moi-e2e.test --dry-run | tee /root/ssh-plan.txt
grep -q 'change  tunnel       create the tunnel moi-' /root/ssh-plan.txt
grep -q 'change  connector    download cloudflared ' /root/ssh-plan.txt
grep -q 'change  dns          the DNS record ssh.moi-e2e.test → the tunnel moi-' /root/ssh-plan.txt
test ! -e /usr/local/lib/moi
test ! -e /etc/systemd/system/moi-tunnel.service

# for real: the binary comes from Cloudflare's release and has the checksum moi knows; the service
# starts under systemd's protections and reads the secret; the tunnel does not exist, so it never
# connects, and the run stops there (after the minute a connector gets).
set +e
moi ssh up --hostname ssh.moi-e2e.test --yes > /root/ssh-up.txt 2>&1
code=$?
set -e
cat /root/ssh-up.txt
test "$code" = 2
grep -q 'moi-tunnel.service) is not connected to Cloudflare after 60 seconds' /root/ssh-up.txt
grep -q 'moi ssh down` removes what was made so far' /root/ssh-up.txt
secret=$(cat /etc/moi/tunnel-token)
if grep -q "$secret" /root/ssh-up.txt; then echo "the tunnel's secret was printed" >&2; exit 1; fi

# the program: one version, in moi's directory, and it runs
program=$(echo /usr/local/lib/moi/cloudflared-*/cloudflared)
"$program" --version
# the secret: root's alone, and on no command line
test "$(stat -c '%a %U' /etc/moi/tunnel-token)" = "600 root"
if grep -q "$secret" /etc/systemd/system/moi-tunnel.service; then echo "the secret is in the unit" >&2; exit 1; fi
# the service: real systemd accepted the unit, runs the pinned program as a user that is not root,
# and cloudflared read the secret from its credential — it answers on its metrics address in the
# shape moi reads, with no edge connection
systemctl is-enabled moi-tunnel.service
systemctl cat moi-tunnel.service
# the metrics address is the free port moi took, kept in the unit's --metrics
metrics=$(grep -o -- '--metrics [0-9.]*:[0-9]*' /etc/systemd/system/moi-tunnel.service | cut -d' ' -f2)
test -n "$metrics"
ready=""
for _ in $(seq 150); do
  if curl -s -o /root/ready.json -w '%{http_code}' "http://$metrics/ready" > /root/ready.code 2>/dev/null && [ -s /root/ready.json ]; then ready=1; break; fi
  sleep 0.2
done
if [ -z "$ready" ]; then journalctl -u moi-tunnel.service --no-pager | tail -30; echo "the connector did not answer on its metrics address" >&2; exit 1; fi
cat /root/ready.json; cat /root/ready.code
grep -q '"readyConnections":0' /root/ready.json
test "$(cat /root/ready.code)" = 503
pid=$(systemctl show -p MainPID --value moi-tunnel.service)
test "$pid" != 0
test "$(stat -c '%u' "/proc/$pid")" != 0
if tr '\0' ' ' < "/proc/$pid/cmdline" | grep "$secret" >/dev/null; then echo "the secret is on the command line" >&2; exit 1; fi
tr '\0' ' ' < "/proc/$pid/cmdline" | grep -- '--no-autoupdate' >/dev/null
# how much the connector takes while it tries (the daemon's own budget does not include it)
ps -o rss=,pcpu= -p "$pid"

# at Cloudflare: the tunnel, and nothing that leads to it
curl -fsS http://127.0.0.1:8787/client/v4/state | tee /root/cf-state.json
grep -q '"records": \[\]' /root/cf-state.json
grep -q '"apps": \[\]' /root/cf-state.json
if grep -q '"PUT \|ssh.moi-e2e.test' /root/cf-state.json; then echo "something leads to a tunnel that is not connected" >&2; exit 1; fi
test "$(sha256sum /etc/moi/moi.toml)" = "$config_before"

# and away: everything that was made for it goes again
moi ssh down 2>&1 | tee /root/ssh-down.txt
test ! -e /etc/systemd/system/moi-tunnel.service
test ! -e /etc/moi/tunnel-token
test ! -e /usr/local/lib/moi
if systemctl is-active --quiet moi-tunnel.service; then echo "a connector is still running" >&2; exit 1; fi
curl -fsS http://127.0.0.1:8787/client/v4/state > /root/cf-state.json
grep -q '"deleted_at": "20' /root/cf-state.json
sed -i '/cloudflare_/d' /etc/moi/secrets.toml
no_denials
echo "ssh up on a real machine: ok"
