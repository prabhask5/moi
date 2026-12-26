#!/usr/bin/env bash
# A fresh server, and `moi init` with every group answered yes (tests/e2e/whole.toml): the shared
# network, backups, Uptime Kuma (moi's own), alerts by email and phone with the status page, Homepage
# (moi's own) with its cards, AdGuard Home (moi's own, port 53 made free) with the names at home in
# the user's Traefik, a public domain at Cloudflare, Beszel (moi's own hub, the agent), the screen at
# login. Then every piece is looked at, and the server is backed up.
# Runs as root inside a throwaway VM; never on a machine anyone cares about.
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
# shellcheck source=tests/e2e/whole-lib.sh
. /root/whole-lib.sh

through_moi docker restic curl cron
systemctl enable --now docker
for unit in cron crond cronie; do systemctl enable --now "$unit" 2>/dev/null && break; done
# Ubuntu's news at login fetches from the internet and fails where the runner's network hiccups:
# a failed unit the old server has nobody would keep
systemctl disable --now motd-news.timer 2>/dev/null || true
systemctl reset-failed motd-news.service 2>/dev/null || true
# `script` gives the screen a terminal of a chosen width (Fedora ships it apart)
command -v script > /dev/null || native util-linux-script || native util-linux
versions

# ---- what was there before moi: the outside services, and the user's proxy with an app behind it
start_cloudflare
owners_record
start_fakes
mkdir -p /opt/services/owner/dynamic /srv/repo /srv/backups
cat > /opt/services/owner/compose.yaml <<'YAML'
services:
  traefik:
    image: traefik:v3.3
    container_name: traefik
    restart: unless-stopped
    ports: ["80:80", "443:443"]
    networks: [web]
    # :z as an owner on a system with SELinux has it, or Traefik could not read its own files
    volumes: ["./dynamic:/etc/traefik/dynamic:z"]
    command:
      - --entrypoints.web.address=:80
      - --entrypoints.websecure.address=:443
      - --providers.file.directory=/etc/traefik/dynamic
      - --providers.file.watch=true
  notes:
    # a page in HTML: moi names a container whose port answers a browser
    image: nginx:1.27-alpine
    container_name: notes
    restart: unless-stopped
    networks: [web]
    labels: ["moi.e2e=owner"]
networks:
  web:
    external: true
YAML
docker compose --project-directory /opt/services/owner up -d
owners > /root/owners-before.txt
ss -lnu > /root/udp-before.txt

# ---- moi init, every group yes, nobody at a terminal
printf 'FAKE-e2e-adguard-password\n' > /root/adguard-password
printf 'FAKE-e2e-beszel-password\n' > /root/beszel-password
printf 'FAKE-e2e-smtp-key\n' > /root/smtp-key
fakes_for_the_daemon
init_everything() {
  moi init --yes --network web --backup-dir /srv/backups --login-screen --ending home \
    --kuma-user admin --alerts email --email-provider other --smtp-host mailpit --smtp-port 1025 \
    --email-user moi --email-key-file /root/smtp-key --email-from alerts@moi-e2e.test --email-to "$owner_email" \
    --no-watchdog --status-page --status-title "e2e" \
    --homepage --adguard-user admin --adguard-password-file /root/adguard-password --adguard-devices none --free-port-53 \
    --beszel --beszel-own-hub --beszel-email "$owner_email" --beszel-password-file /root/beszel-password \
    2>&1 | tee "$1"
}
started=$SECONDS
init_everything /root/init.txt
latest=/root/init.txt
echo "moi init took $((SECONDS - started)) s"
# what an owner does when an image could not be downloaded (the registry was away for longer than init
# tries) or an app was slower to start than init waits (Uptime Kuma's first start on a nested VM):
# `moi init` again, which goes on from where it stopped
unfinished() {
  grep -q 'does not answer yet' "$latest" && return
  for container in uptime-kuma moi-adguard homepage beszel; do
    docker inspect "$container" > /dev/null 2>&1 || return 0
  done
  return 1
}
for again in 1 2; do
  unfinished || break
  # why, in the log of a run that fails later
  tr -s ' \n' ' ' < "$latest" | grep -oE 'docker compose up in .{0,400}' || true
  echo "moi init again ($again): $(grep -oE '[A-Za-z ]+ was started and does not answer yet|in /opt/services/[a-z-]+ failed' "$latest" | sort -u | tr '\n' ';')"
  sleep 30
  latest=/root/init-again-$again.txt
  init_everything "$latest"
  cat "$latest" >> /root/init.txt
done
# an app that was slow to answer says why in its log, even where a later run went on
if grep -q 'does not answer yet' /root/init.txt; then
  for container in uptime-kuma moi-adguard homepage beszel; do
    echo "== docker logs $container"; docker logs --tail 40 "$container" 2>&1 || true
  done
fi
# the public domain: its token as the user gives it, then the group named again
printf 'FAKEe2eapitoken' | moi secret set cloudflare_api_token --stdin
# the tunnel, its connector (the stand-in, checked as cloudflared is, connected through the fake's
# edge), and the wildcard record that leads every name to it
moi init --yes --domain "$zone" 2>&1 | tee /root/init-domain.txt
# what changed is summed up at the end, its lines wrapped: read as one line
tr -s ' \n' ' ' < /root/init-domain.txt > /root/init-domain.flat
grep -q 'moi-tunnel.service): none → cloudflared [0-9.]* enabled at boot and running, 4 connections to Cloudflare' /root/init-domain.flat
grep -qF "DNS record *.$zone: none: the zone had none → CNAME → the tunnel moi-" /root/init-domain.flat
# the backups' repository: a local one stands in for R2, which has no fake here
cat >> /etc/moi/moi.toml <<'TOML'

[backup.offsite]
repository = "/srv/repo"
password = "secret:restic_password"
keep = { daily = 7, weekly = 4, monthly = 6 }
TOML
printf 'fake-e2e-repository-password' | moi secret set restic_password --stdin
RESTIC_PASSWORD=fake-e2e-repository-password restic -r /srv/repo init
moi config check > /dev/null

# ---- every piece
systemctl is-active moi.service
for container in uptime-kuma moi-adguard homepage beszel; do
  test "$(docker inspect -f '{{.State.Running}}' "$container")" = true
done
systemctl is-active moi-metrics-agent.service
test -e /etc/profile.d/moi.sh
moi config check | grep -A3 '^\[archive\]' | tee /root/archive.txt
grep -q 'keep = "14d"' /root/archive.txt
# the daemon's first round: names, rewrites, cards, monitors (each job runs once at the start)
for _ in $(seq 60); do
  moi route list > /root/routes.txt 2>&1 || true
  grep -q 'notes.home' /root/routes.txt && break
  sleep 5
done
cat /root/routes.txt
address=$(ip -4 route get 192.0.2.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')
for _ in $(seq 60); do
  [ "$(ask_dns notes.home "$address" 2> /dev/null)" = "$address" ] && break
  sleep 5
done
test "$(ask_dns notes.home "$address")" = "$address"
ls -lZ /opt/services/owner/dynamic
curl -fsS -H 'Host: notes.home' http://127.0.0.1/ | grep 'Welcome to nginx' >/dev/null
# the server itself still asks public DNS servers, and port 53 is AdGuard Home's
grep -q 'DNS=9.9.9.9 1.1.1.1' /etc/systemd/resolved.conf.d/moi.conf
# Uptime Kuma: moi's monitors, the alert sent through, the status page
moi monitors sync
moi monitors list | tee /root/monitors.txt
grep -q 'moi' /root/monitors.txt
moi monitors test
curl -fsS http://127.0.0.1:8025/api/v1/messages | grep "$owner_email" >/dev/null
grep -q 'status' /root/init.txt
# Homepage's card for the app
for _ in $(seq 30); do grep -q 'notes' /opt/services/homepage/config/services.yaml 2> /dev/null && break; sleep 5; done
grep -q 'notes' /opt/services/homepage/config/services.yaml
# Beszel: the hub knows this server, and the agent answers it
for _ in $(seq 30); do moi status > /root/status.txt 2>&1 && grep -qi 'beszel' /root/status.txt && break; sleep 5; done
cat /root/status.txt
# Beszel: the folder the hub shares made root-only, as its container can leave it, before `moi init beszel`.
# Without a terminal it is said with its owner and mode, and left as it is (--yes never answers);
# the user's own chmod lets the agent through again
shared=/opt/services/beszel/beszel_socket
chmod 0700 "$shared"
moi init beszel --yes 2>&1 | tee /root/init-beszel-0700.txt
# (the text wraps at the terminal's width: read as one line)
said=$(tr -s ' \n' ' ' < /root/init-beszel-0700.txt)
grep -qF "$shared is drwx------ root root (0700): the agent (user moi-metrics) cannot reach its socket through it" <<< "$said"
grep -qF "\`moi init beszel\` at a terminal asks to add o+x to $shared" <<< "$said"
test "$(stat -c %a "$shared")" = 700
chmod 0711 "$shared"
systemctl restart moi-metrics-agent.service
# the daemon's `metrics` job looks every minute: `moi status` says what it found
for _ in $(seq 36); do
  moi status > /root/status-0711.txt 2>&1 || true
  grep -qE '^ *metrics +ok' /root/status-0711.txt && break
  sleep 5
done
cat /root/status-0711.txt
grep -qE '^ *metrics +ok' /root/status-0711.txt
# Cloudflare: what the domain group made, and the user's record untouched
cloudflare_state | tee /root/cf-state-old.json
cloudflare_state | python3 -c 'import json, sys; records = json.load(sys.stdin)["result"]["records"]; assert [r for r in records if r["type"] == "CNAME" and r["name"] == "*.'"$zone"'"], records'
moi cloudflare status | tee /root/cloudflare-status.txt
# exit 1 says a part in use does not work; the lines say which
moi doctor | tee /root/doctor.txt || [ "${PIPESTATUS[0]}" -eq 1 ]
for part in 'Names of the apps' 'AdGuard Home' 'Homepage' 'Beszel'; do grep -qE "^ *works +$part" /root/doctor.txt; done

# ---- moi's app: its name in the tunnel, its services, and everything a phone does with it
moi init app --yes 2>&1 | tee /root/init-app.txt
use_the_app

# ---- the screen with everything on, as an owner sees it, and what the daemon costs
sleep 60
screen_at 76 | tee /root/screen-76.txt
screen_at 40 | tee /root/screen-40.txt
wc -l /root/screen-76.txt /root/screen-40.txt
pid=$(systemctl show -p MainPID --value moi.service)
read -r ticks_before < <(awk '{print $14 + $15}' "/proc/$pid/stat")
sleep 120
read -r ticks_after < <(awk '{print $14 + $15}' "/proc/$pid/stat")
rss=$(awk '/^VmHWM:/ {printf "%.1f", $2 / 1024}' "/proc/$pid/status")
cpu=$(awk -v a="$ticks_before" -v b="$ticks_after" -v t="$(getconf CLK_TCK)" 'BEGIN {printf "%.2f", 100 * (b - a) / t / 120}')
echo "daemon with everything on: peak RSS ${rss} MB, CPU ${cpu} % over two idle minutes" | tee /root/budget.txt

# ---- backed up, for the rebuild
moi snapshot
moi backup
moi push
sleep 20
verify_whole
# as the rebuilt server finds the account
cloudflare_state > /root/cf-state-old.json
cat /root/screen-76.txt /root/screen-40.txt /root/budget.txt
