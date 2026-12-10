#!/usr/bin/env bash
# The real services the integration tests (`MOI_IT=1 cargo test -- --ignored`) talk to, in Docker:
# Uptime Kuma 1.23.17 and 2.5.13 (the release moi installs: `monitors::install::VERSION`, which
# tests/alerts.rs holds equal to this file), and for the alerts a second pair of them on one network with
# a mail server that keeps what it gets (Mailpit) and an ntfy (moi's own Kuma is started by its
# test, from moi's compose file, in MOI_IT_KUMA_DIR), Postgres 16, an S3-compatible server (CloudServer, which checks
# SigV4, so presigned links are really tested), AdGuard Home v0.107.43, the oldest release moi
# talks to (moi's own AdGuard Home is started by its test, from moi's compose file, in
# MOI_IT_ADGUARD_DIR); two Homepages: one from the first configuration moi writes, one that has
# only its services.yaml mounted; and for the proxy routes a small web server behind Traefik 3 (once
# as it comes, once redirecting all plain HTTP to HTTPS) and Nginx Proxy Manager; and two of Beszel's
# hubs, each sharing a folder with this machine: the release moi installs (BESZEL_VERSION, which
# tests/beszel.rs holds equal to `beszel::install::VERSION`) and an older one, for an agent that is
# newer than its hub (the agents are started by their tests, with the key the hub then has). Prints
# the MOI_IT_* variables the tests read.
#
#   scripts/it-services.sh up      start them and wait until each answers
#   scripts/it-services.sh proxies start only the proxies and their web server
#   scripts/it-services.sh beszel  start only Beszel's two hubs
#   scripts/it-services.sh env     print the variables (eval "$(scripts/it-services.sh env)")
#   scripts/it-services.sh down    remove them
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
homepage=${TMPDIR:-/tmp}/moi-it-homepage

adguard_old=adguard/adguardhome:v0.107.43
adguard_dir=${MOI_IT_ADGUARD_DIR:-${TMPDIR:-/tmp}/moi-it-adguard}
# Where the Traefiks' watched directories are: each under a root that a test's fixture host writes into.
# Under TMPDIR like the rest, so that what one CI attempt wrote is not there for the next (the
# pipeline gives each attempt a TMPDIR of its own).
proxy_dir=${MOI_IT_DIR:-${TMPDIR:-/tmp}/moi-it}/proxy
kuma_new=louislam/uptime-kuma:2.5.13
kuma_dir=${MOI_IT_KUMA_DIR:-${TMPDIR:-/tmp}/moi-it-kuma}
BESZEL_VERSION=0.21.2
beszel_older=0.20.0
beszel_dir=${MOI_IT_BESZEL_DIR:-${TMPDIR:-/tmp}/moi-it-beszel}

traefik() {
  local name=$1 http=$2 https=$3
  shift 3
  mkdir -p "$proxy_dir/$name/etc/traefik/dynamic"
  docker run -d --name "moi-it-$name" --network moi-it-proxy -p "127.0.0.1:$http:80" -p "127.0.0.1:$https:443" \
    -v "$proxy_dir/$name/etc/traefik/dynamic:/etc/traefik/dynamic" traefik:v3 \
    --entrypoints.web.address=:80 --entrypoints.websecure.address=:443 \
    --providers.file.directory=/etc/traefik/dynamic --providers.file.watch=true "$@" >/dev/null
}

proxies() {
  rm -rf "$proxy_dir"
  docker network create moi-it-proxy >/dev/null
  docker run -d --name moi-it-web --network moi-it-proxy traefik/whoami >/dev/null
  traefik traefik 8480 8443
  traefik traefik-https 8481 8444 --entrypoints.web.http.redirections.entrypoint.to=websecure \
    --entrypoints.web.http.redirections.entrypoint.scheme=https
  # it refuses to start without its two volumes
  docker run -d --name moi-it-npm --network moi-it-proxy -p 127.0.0.1:8580:80 -p 127.0.0.1:8581:81 \
    -v /data -v /etc/letsencrypt -e INITIAL_ADMIN_EMAIL=moi-it@example.com \
    -e INITIAL_ADMIN_PASSWORD=FAKE-npm-passw0rd-for-CI jc21/nginx-proxy-manager:2 >/dev/null
  wait_for "Traefik" bash -c 'curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:8480 | grep -q 404'
  wait_for "the Traefik that redirects" bash -c 'curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:8481 | grep -q 30'
  # its nginx answers 502 until the application behind it has made its first user
  wait_for "Nginx Proxy Manager" bash -c 'curl -fsS http://127.0.0.1:8581/api/ | grep -q "\"setup\":true"'
}

# Beszel's hubs. Neither has a user: making the first one is what the tests do. The folder each
# shares with this machine is where an agent's socket and the relay's are put, in `moi/`, which
# anybody may write to: the agent's container is root, the relay runs as whoever runs the tests.
beszel() {
  rm -rf "$beszel_dir" 2>/dev/null || true
  mkdir -p "$beszel_dir/pinned/moi" "$beszel_dir/older/moi"
  chmod 777 "$beszel_dir/pinned/moi" "$beszel_dir/older/moi"
  docker run -d --name moi-it-beszel -p 127.0.0.1:8190:8090 -v "$beszel_dir/pinned:/beszel_socket" \
    "henrygd/beszel:$BESZEL_VERSION" >/dev/null
  docker run -d --name moi-it-beszel-older -p 127.0.0.1:8191:8090 -v "$beszel_dir/older:/beszel_socket" \
    "henrygd/beszel:$beszel_older" >/dev/null
  docker pull -q "henrygd/beszel-agent:$BESZEL_VERSION" >/dev/null
  wait_for "Beszel's hub $BESZEL_VERSION" curl -fsS -o /dev/null http://127.0.0.1:8190/api/health
  wait_for "Beszel's hub $beszel_older" curl -fsS -o /dev/null http://127.0.0.1:8191/api/health
}

up() {
  # Two Kumas of their own for the alerts (the monitors' tests start from Kumas nobody has touched);
  # they send their test notifications to these two, by name, over this network.
  docker network create moi-it-alerts >/dev/null
  # any login is taken, without TLS: what is tested is that Kuma sends what moi told it to
  docker run -d --name moi-it-mail --network moi-it-alerts -p 127.0.0.1:8025:8025 \
    -e MP_SMTP_AUTH_ACCEPT_ANY=1 -e MP_SMTP_AUTH_ALLOW_INSECURE=1 axllent/mailpit:v1.21 >/dev/null
  docker run -d --name moi-it-ntfy --network moi-it-alerts -p 127.0.0.1:8090:80 \
    -e NTFY_BASE_URL=http://moi-it-ntfy binwiederhier/ntfy:v2.11.0 serve >/dev/null
  docker run -d --name moi-it-alerts-kuma --network moi-it-alerts -p 127.0.0.1:3011:3001 louislam/uptime-kuma:1.23.17 >/dev/null
  docker run -d --name moi-it-alerts-kuma2 --network moi-it-alerts -p 127.0.0.1:3012:3001 -e UPTIME_KUMA_DB_TYPE=sqlite "$kuma_new" >/dev/null
  docker run -d --name moi-it-kuma -p 3001:3001 louislam/uptime-kuma:1.23.17 >/dev/null
  # The 2.x line: other columns, other required fields (SQLite chosen up front, so no setup page for it).
  docker run -d --name moi-it-kuma2 -p 3002:3001 -e UPTIME_KUMA_DB_TYPE=sqlite "$kuma_new" >/dev/null
  docker run -d --name moi-it-postgres -p 5432:5432 -e POSTGRES_PASSWORD=fake-password postgres:16 >/dev/null
  docker run -d --name moi-it-s3 -p 8000:8000 -e S3BACKEND=mem -e REMOTE_MANAGEMENT_DISABLE=1 \
    -e SCALITY_ACCESS_KEY_ID=fakeaccesskey -e SCALITY_SECRET_ACCESS_KEY=fakesecretkey123 \
    zenko/cloudserver:latest >/dev/null
  # The first configuration as the module writes it: tests/homepage.rs holds these files equal to it.
  rm -rf "$homepage" 2>/dev/null || true
  mkdir -p "$homepage"
  cp -r "$root/tests/fixtures/expected/homepage-first" "$homepage/first"
  docker compose -f "$homepage/first/compose.yaml" up -d --quiet-pull >/dev/null
  # The same version with one file as the mount, which a file renamed into its place never reaches.
  cp "$root/tests/fixtures/homepage/docs-groups.yaml" "$homepage/services.yaml"
  docker run -d --name moi-it-homepage-file -p 3004:3000 -e HOMEPAGE_ALLOWED_HOSTS=localhost:3004 \
    -v "$homepage/services.yaml:/app/config/services.yaml" \
    "$(sed -n 's/^ *image: \(.*\/homepage:.*\)$/\1/p' "$homepage/first/compose.yaml")" >/dev/null
  # Behind published ports, the other way people run it. Its DNS port is published on TCP only:
  # that is what moi asks on, and no test may depend on what else holds port 53 here.
  docker run -d --name moi-it-adguard-old -p 127.0.0.1:3003:3000 -p 127.0.0.1:5303:53/tcp "$adguard_old" >/dev/null
  wait_for "Uptime Kuma 1.23" curl -fsS -o /dev/null http://localhost:3001
  wait_for "Uptime Kuma 2" curl -fsS -o /dev/null http://localhost:3002
  wait_for "Uptime Kuma 1.23 for the alerts" curl -fsS -o /dev/null http://127.0.0.1:3011
  wait_for "Uptime Kuma 2 for the alerts" curl -fsS -o /dev/null http://127.0.0.1:3012
  wait_for "the mail server" curl -fsS -o /dev/null http://127.0.0.1:8025/api/v1/info
  wait_for "ntfy" curl -fsS -o /dev/null http://127.0.0.1:8090/v1/health
  wait_for "Postgres" docker exec moi-it-postgres pg_isready -q -U postgres
  wait_for "the S3 server" bash -c 'curl -s -o /dev/null -w "%{http_code}" http://localhost:8000 | grep -qE "^[1-5]"'
  wait_for "Homepage" curl -fsS -o /dev/null http://localhost:3005/api/services
  wait_for "Homepage with one file" curl -fsS -o /dev/null http://localhost:3004/api/services
  wait_for "AdGuard Home $adguard_old" curl -fsS -o /dev/null http://127.0.0.1:3003/control/install/get_addresses
  # its first-time setup, as its own page does it
  curl -fsS -o /dev/null -X POST -H 'Content-Type: application/json' http://127.0.0.1:3003/control/install/configure \
    -d '{"web":{"ip":"0.0.0.0","port":3000},"dns":{"ip":"0.0.0.0","port":53},"username":"moi","password":"fake-password"}'
  proxies
  beszel
}

wait_for() {
  local what=$1
  shift
  for _ in $(seq 1 120); do
    if "$@" >/dev/null 2>&1; then
      echo "$what is up"
      return 0
    fi
    sleep 1
  done
  echo "$what did not come up in 2 minutes" >&2
  docker logs "$(docker ps -aq --filter name=moi-it- | head -1)" 2>&1 | tail -20 >&2 || true
  return 1
}

env_vars() {
  cat <<'VARS'
export MOI_IT=1
export MOI_IT_KUMA_URL=http://localhost:3001
export MOI_IT_KUMA2_URL=http://localhost:3002
export MOI_IT_ALERTS_KUMA_URL=http://127.0.0.1:3011
export MOI_IT_ALERTS_KUMA2_URL=http://127.0.0.1:3012
export MOI_IT_MAIL_SMTP=moi-it-mail:1025
export MOI_IT_MAIL_URL=http://127.0.0.1:8025
export MOI_IT_NTFY_SERVER=http://moi-it-ntfy
export MOI_IT_NTFY_URL=http://127.0.0.1:8090
export MOI_IT_ALERTS_NETWORK=moi-it-alerts
export MOI_IT_PG_URL=postgres://postgres:fake-password@localhost:5432/postgres
export MOI_IT_S3_ENDPOINT=http://localhost:8000
export MOI_IT_S3_ACCESS_KEY=fakeaccesskey
export MOI_IT_S3_SECRET_KEY=fakesecretkey123
export MOI_IT_HOMEPAGE_URL=http://localhost:3005
export MOI_IT_HOMEPAGE_FILE_URL=http://localhost:3004
export MOI_IT_ADGUARD_OLD_URL=http://127.0.0.1:3003
export MOI_IT_ADGUARD_OLD_DNS=127.0.0.1:5303
export MOI_IT_NPM_EMAIL=moi-it@example.com
export MOI_IT_NPM_PASSWORD=FAKE-npm-passw0rd-for-CI
VARS
  echo "export MOI_IT_HOMEPAGE_DIR=$homepage/first"
  echo "export MOI_IT_HOMEPAGE_FILE=$homepage/services.yaml"
  echo "export MOI_IT_PROXY_DIR=$proxy_dir"
  echo "export MOI_IT_KUMA_DIR=$kuma_dir"
  echo "export MOI_IT_BESZEL_URL=http://127.0.0.1:8190"
  echo "export MOI_IT_BESZEL_OLDER_URL=http://127.0.0.1:8191"
  echo "export MOI_IT_BESZEL_DIR=$beszel_dir"
  echo "export MOI_IT_BESZEL_AGENT=henrygd/beszel-agent:$BESZEL_VERSION"
  # moi's own runs on the host's network, where port 53 of every address is often the system
  # resolver's: its DNS server gets the address of Docker's bridge, which nothing else listens on
  echo "export MOI_IT_ADGUARD_DIR=$adguard_dir"
  echo "export MOI_IT_ADGUARD_DNS=$(docker network inspect bridge -f '{{(index .IPAM.Config 0).Gateway}}')"
}

down() {
  # moi's own Kuma, and what it wrote as root: a container takes that away
  if [[ -d $kuma_dir ]]; then
    docker compose --project-directory "$kuma_dir" down >/dev/null 2>&1 || true
    docker run --rm --entrypoint rm -v "$kuma_dir:/dir" "$kuma_new" -rf /dir/data >/dev/null 2>&1 || true
    rm -rf "$kuma_dir"
  fi
  docker rm -fv moi-it-mail moi-it-ntfy moi-it-alerts-kuma moi-it-alerts-kuma2 >/dev/null 2>&1 || true
  docker rm -f moi-it-kuma moi-it-kuma2 moi-it-postgres moi-it-s3 moi-it-homepage-file moi-it-adguard-old moi-adguard >/dev/null 2>&1 || true
  if [[ -f $homepage/first/compose.yaml ]]; then
    docker compose -f "$homepage/first/compose.yaml" down >/dev/null 2>&1 || true
  fi
  # Homepage's log directory is root's: what cannot be removed stays in the temporary directory
  rm -rf "$homepage" 2>/dev/null || true
  # what moi's own wrote is root's: a container takes it away
  if [[ -d $adguard_dir ]]; then
    docker run --rm --entrypoint rm -v "$adguard_dir:/dir" "$adguard_old" -rf /dir/conf /dir/work >/dev/null 2>&1 || true
    rm -rf "$adguard_dir"
  fi
  docker rm -fv moi-it-web moi-it-traefik moi-it-traefik-https moi-it-npm >/dev/null 2>&1 || true
  docker rm -fv moi-it-beszel moi-it-beszel-older moi-it-beszel-agent moi-it-beszel-agent-older moi-it-beszel-vm >/dev/null 2>&1 || true
  # the sockets in it are root's, in directories anybody may write to
  rm -rf "$beszel_dir" 2>/dev/null || true
  docker network rm moi-it-proxy moi-it-alerts >/dev/null 2>&1 || true
  rm -rf "$proxy_dir"
}

case "${1:-}" in
  up) up ;;
  proxies) proxies ;;
  beszel) beszel ;;
  env) env_vars ;;
  down) down ;;
  *) echo "usage: scripts/it-services.sh up|proxies|beszel|env|down" >&2; exit 2 ;;
esac
