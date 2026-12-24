#!/usr/bin/env bash
# The real services the integration tests (`standards run integration`) talk to, in Docker:
# Uptime Kuma 1.23.17 and 2.5.13 (the release moi installs: `monitors::install::VERSION`, which
# tests/suite/alerts.rs holds equal to this file), and for the alerts a second pair of them on one network with
# a mail server that keeps what it gets (Mailpit) and an ntfy (moi's own Kuma is started by its
# test, from moi's compose file, in MOI_IT_KUMA_DIR), Postgres 16, an S3-compatible server (CloudServer, which checks
# SigV4, so presigned links are really tested), AdGuard Home v0.107.43, the oldest release moi
# talks to (moi's own AdGuard Home is started by its test, from moi's compose file, in
# MOI_IT_ADGUARD_DIR); three Homepages: one from the first configuration moi writes, one that has
# only its services.yaml mounted; and for the proxy routes a small web server behind Traefik 3 (once
# as it comes, once redirecting all plain HTTP to HTTPS) and Nginx Proxy Manager. For the updates: a registry on
# port 5055. For the house: a
# DHCP server on a bridge of its own (dnsmasq), which moi's AdGuard Home must find and never stand
# beside; Pebble, Let's Encrypt's test server, with its DNS server (pebble-challtestsrv) that the tests'
# fake Cloudflare API fills, and lego in the release moi pins, checked against the same checksum; a
# small UPnP gateway (tests/it/igd.py). And two of Beszel's hubs, each sharing a folder with
# this machine: the release moi installs (BESZEL_VERSION, which tests/suite/beszel.rs holds equal to
# `beszel::install::VERSION`) and an older one, for an agent that is newer than its hub, and a third of
# the pinned release for an agent of the older one: moi moves its hub on, and the agents of the devbox
# follow only at their next `moi devbox up` (the agents are started by their tests, with the key the
# hub then has). Prints the MOI_IT_* variables the tests
# read, and the knobs that point moi's certificate at Pebble.
#
#   tests/it/services.sh up      start them and wait until each answers
#   tests/it/services.sh proxies start only the proxies and their web server
#   tests/it/services.sh beszel  start only Beszel's two hubs
#   tests/it/services.sh env     print the variables (eval "$(tests/it/services.sh env)")
#   tests/it/services.sh down    remove them
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
homepage=${TMPDIR:-/tmp}/moi-it-homepage
# the limit of privileged ports as it was before `up` lowered it, for `down` to put back
port_start=${TMPDIR:-/tmp}/moi-it-unprivileged-port-start

adguard_old=adguard/adguardhome:v0.107.43
adguard_dir=${MOI_IT_ADGUARD_DIR:-${TMPDIR:-/tmp}/moi-it-adguard}
# Where the Traefiks' watched directories are: each under a root that a test's fixture host writes into.
# Under TMPDIR like the rest, so that what one CI attempt wrote is not there for the next (the
# pipeline gives each attempt a TMPDIR of its own).
# never below /tmp: what an app keeps there is the machine's own to moi, and no update copies it
updates_dir=${MOI_IT_UPDATES_DIR:-$HOME/.cache/moi-it-updates}
proxy_dir=${MOI_IT_DIR:-${TMPDIR:-/tmp}/moi-it}/proxy
kuma_new=louislam/uptime-kuma:2.5.13
kuma_dir=${MOI_IT_KUMA_DIR:-${TMPDIR:-/tmp}/moi-it-kuma}
BESZEL_VERSION=0.21.2
beszel_older=0.20.0
beszel_dir=${MOI_IT_BESZEL_DIR:-${TMPDIR:-/tmp}/moi-it-beszel}
acme_dir=${MOI_IT_DIR:-${TMPDIR:-/tmp}/moi-it}/acme
pebble_version=2.10.3
# the release src/certificate.rs pins, and its checksum there (tests/certificate_it.rs holds them equal)
lego_version=5.9.0
lego_sha256=996d191bd3684e812df703d8dd72cf4f8afe8965f41c5bf49da1f2df9904a793

# with the release and the flags of moi's own (src/proxy/own.rs; tests/suite/own_proxy.rs holds them equal)
traefik() {
  local name=$1 http=$2 https=$3
  shift 3
  mkdir -p "$proxy_dir/$name/etc/traefik/dynamic"
  docker run -d --name "moi-it-$name" --network moi-it-proxy -p "127.0.0.1:$http:80" -p "127.0.0.1:$https:443" \
    -v "$proxy_dir/$name/etc/traefik/dynamic:/etc/traefik/dynamic" traefik:v3.8.3 \
    --global.checknewversion=false --global.sendanonymoususage=false \
    --entrypoints.web.address=:80 --entrypoints.websecure.address=:443 --entrypoints.traefik.address=:8080 \
    --providers.file.directory=/etc/traefik/dynamic --providers.file.watch=true \
    --api.insecure=true --ping=true "$@" >/dev/null
}

proxies() {
  rm -rf "$proxy_dir"
  docker network create moi-it-proxy >/dev/null
  docker run -d --name moi-it-web --network moi-it-proxy traefik/whoami >/dev/null
  traefik traefik 8480 8443
  traefik traefik-https 8481 8444 --entrypoints.web.http.redirections.entrypoint.to=websecure \
    --entrypoints.web.http.redirections.entrypoint.scheme=https
  # it refuses to start without its two volumes
  docker run -d --name moi-it-npm --network moi-it-proxy -p 127.0.0.1:8580:80 -p 127.0.0.1:8581:81 -p 127.0.0.1:8543:443 \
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
  mkdir -p "$beszel_dir/pinned/moi" "$beszel_dir/older/moi" "$beszel_dir/newer/moi"
  chmod 777 "$beszel_dir/pinned/moi" "$beszel_dir/older/moi" "$beszel_dir/newer/moi"
  docker run -d --name moi-it-beszel -p 127.0.0.1:8190:8090 -v "$beszel_dir/pinned:/beszel_socket" \
    "henrygd/beszel:$BESZEL_VERSION" >/dev/null
  docker run -d --name moi-it-beszel-older -p 127.0.0.1:8191:8090 -v "$beszel_dir/older:/beszel_socket" \
    "henrygd/beszel:$beszel_older" >/dev/null
  docker run -d --name moi-it-beszel-newer -p 127.0.0.1:8192:8090 -v "$beszel_dir/newer:/beszel_socket" \
    "henrygd/beszel:$BESZEL_VERSION" >/dev/null
  docker pull -q "henrygd/beszel-agent:$BESZEL_VERSION" >/dev/null
  docker pull -q "henrygd/beszel-agent:$beszel_older" >/dev/null
  wait_for "Beszel's hub $BESZEL_VERSION" curl -fsS -o /dev/null http://127.0.0.1:8190/api/health
  wait_for "Beszel's hub $beszel_older" curl -fsS -o /dev/null http://127.0.0.1:8191/api/health
  wait_for "Beszel's third hub" curl -fsS -o /dev/null http://127.0.0.1:8192/api/health
}

# What the house needs (ARCHITECTURE.md § The house): a DHCP server that answers, Let's Encrypt's test
# server and its DNS server, lego, a UPnP gateway.
house() {
  rm -rf "$acme_dir"
  mkdir -p "$acme_dir"
  # a bridge of its own with a name moi can give AdGuard Home, and dnsmasq handing out addresses on it
  docker network create --subnet 10.231.0.0/24 --gateway 10.231.0.1 \
    -o com.docker.network.bridge.name=moi-it-dhcp0 moi-it-dhcp >/dev/null
  docker run -d --name moi-it-dhcp --network moi-it-dhcp --ip 10.231.0.2 --cap-add NET_ADMIN alpine:3.21 \
    sh -c 'apk add --no-cache dnsmasq >/dev/null && exec dnsmasq --no-daemon --port=0 --dhcp-authoritative --dhcp-range=10.231.0.100,10.231.0.200,1h' >/dev/null
  docker network create moi-it-acme >/dev/null
  docker run -d --name moi-it-challtestsrv --network moi-it-acme -p 127.0.0.1:8055:8055 \
    -p 127.0.0.1:8053:8053/udp -p 127.0.0.1:8053:8053/tcp \
    "ghcr.io/letsencrypt/pebble-challtestsrv:$pebble_version" -defaultIPv4 "" -defaultIPv6 "" >/dev/null
  docker run -d --name moi-it-pebble --network moi-it-acme -p 127.0.0.1:14000:14000 -p 127.0.0.1:15000:15000 \
    -e PEBBLE_VA_NOSLEEP=1 -e PEBBLE_WFE_NONCEREJECT=0 \
    "ghcr.io/letsencrypt/pebble:$pebble_version" -dnsserver moi-it-challtestsrv:8053 >/dev/null
  docker network create moi-it-upnp >/dev/null
  docker run -d --name moi-it-igd --network moi-it-upnp -v "$root/tests/it/igd.py:/igd.py:ro" \
    python:3.13-alpine python3 /igd.py >/dev/null
  curl -fsSL -o "$acme_dir/lego.tar.gz" \
    "https://github.com/go-acme/lego/releases/download/v$lego_version/lego_v${lego_version}_linux_amd64.tar.gz"
  echo "$lego_sha256  $acme_dir/lego.tar.gz" | sha256sum -c --quiet
  tar -xzf "$acme_dir/lego.tar.gz" -C "$acme_dir" lego
  wait_for "Pebble" curl -fsSk -o /dev/null https://127.0.0.1:14000/dir
  wait_for "Pebble's DNS server" curl -fsS -o /dev/null -X POST -d '{"host":"probe.example.com."}' http://127.0.0.1:8055/clear-txt
  wait_for "the UPnP gateway" docker exec moi-it-igd python3 -c 'import urllib.request; urllib.request.urlopen("http://127.0.0.1:5000/rootDesc.xml")'
  wait_for "the DHCP server" docker exec moi-it-dhcp pgrep dnsmasq
  # moi asks the bridge itself whether a DHCP server answers, from port 68, as the tests' user: while
  # these services run, ports from 67 up are not privileged; `down` puts the limit back
  local start
  start=$(sysctl -n net.ipv4.ip_unprivileged_port_start)
  if ((start > 67)) && [[ $(id -u) != 0 ]]; then
    [[ -f $port_start ]] || echo "$start" >"$port_start"
    sudo -n sysctl -qw net.ipv4.ip_unprivileged_port_start=67
  fi
  # the root Pebble's own web server is signed with, for lego
  docker cp moi-it-pebble:/test/certs/pebble.minica.pem "$acme_dir/pebble.minica.pem" >/dev/null
}

# The programs the tests run themselves: restic, and PyYAML, a full reader of YAML.
programs() {
  local need=()
  command -v restic >/dev/null || need+=(restic)
  python3 -c 'import yaml' 2>/dev/null || need+=(python3-yaml)
  if ((${#need[@]})); then
    command -v apt-get >/dev/null || { echo "install ${need[*]} first" >&2; return 1; }
    sudo -n apt-get update -q
    sudo -n apt-get install -y -q "${need[@]}"
  fi
}

# A registry, and the app whose releases the updates' tests push to it (tests/updates_it.rs): it writes
# which release it is into what it keeps, serves it, and ends at once where it is told to be bad.
updates() {
  docker run -d --name moi-it-registry -p 127.0.0.1:5055:5000 registry:2 >/dev/null
  docker build -q -t moi-it-app - >/dev/null <<'DOCKER'
FROM busybox:1.37
RUN mkdir -p /www && printf '%s\n' 'umask 000' 'echo "$APP_VERSION" > /config/ran' '[ "$APP_BAD" != 1 ] || exit 1' \
  'echo "$APP_VERSION" > /www/healthz' 'exec httpd -f -p "${PORT:-8080}" -h /www' > /run.sh && mkdir -p /config
HEALTHCHECK --interval=1s --timeout=2s --retries=3 CMD wget -q -O /dev/null "http://127.0.0.1:${PORT:-8080}/healthz"
CMD ["sh", "/run.sh"]
DOCKER
  wait_for "the registry" curl -fsS -o /dev/null http://127.0.0.1:5055/v2/
}

up() {
  programs
  updates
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
  # The first configuration as the module writes it: tests/suite/homepage.rs holds these files equal to it.
  rm -rf "$homepage" 2>/dev/null || true
  mkdir -p "$homepage"
  cp -r "$root/tests/fixtures/expected/homepage-first" "$homepage/first"
  docker compose -f "$homepage/first/compose.yaml" up -d --quiet-pull >/dev/null
  # The same version with one file as the mount, which a file renamed into its place never reaches.
  cp "$root/tests/fixtures/homepage/docs-groups.yaml" "$homepage/services.yaml"
  docker run -d --name moi-it-homepage-file -p 3004:3000 -e HOMEPAGE_ALLOWED_HOSTS=localhost:3004 \
    -v "$homepage/services.yaml:/app/config/services.yaml" \
    "$(sed -n 's/^ *image: \(.*\/homepage:.*\)$/\1/p' "$homepage/first/compose.yaml")" >/dev/null
  # A Homepage of a user's that was there before moi: its own cards, its own name for Docker in
  # docker.yaml, and the socket itself. moi's cards go into it, and nothing else of it may change.
  mkdir -p "$homepage/owner"
  cp "$root/tests/fixtures/homepage/docs-groups.yaml" "$homepage/owner/services.yaml"
  printf 'my-docker:\n  socket: /var/run/docker.sock\n' >"$homepage/owner/docker.yaml"
  docker run -d --name moi-it-homepage-owner -p 3006:3000 -e HOMEPAGE_ALLOWED_HOSTS=localhost:3006 \
    -v "$homepage/owner:/app/config" -v /var/run/docker.sock:/var/run/docker.sock:ro \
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
  wait_for "Homepage of a user's" curl -fsS -o /dev/null http://localhost:3006/api/services
  wait_for "AdGuard Home $adguard_old" curl -fsS -o /dev/null http://127.0.0.1:3003/control/install/get_addresses
  # its first-time setup, as its own page does it
  curl -fsS -o /dev/null -X POST -H 'Content-Type: application/json' http://127.0.0.1:3003/control/install/configure \
    -d '{"web":{"ip":"0.0.0.0","port":3000},"dns":{"ip":"0.0.0.0","port":53},"username":"moi","password":"fake-password"}'
  proxies
  beszel
  house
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
export MOI_IT_REGISTRY=127.0.0.1:5055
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
export MOI_IT_HOMEPAGE_OWNER_URL=http://localhost:3006
export MOI_IT_ADGUARD_OLD_URL=http://127.0.0.1:3003
export MOI_IT_ADGUARD_OLD_DNS=127.0.0.1:5303
export MOI_IT_NPM_EMAIL=moi-it@example.com
export MOI_IT_NPM_PASSWORD=FAKE-npm-passw0rd-for-CI
export MOI_IT_DHCP_INTERFACE=moi-it-dhcp0
export MOI_IT_PEBBLE_ROOTS=https://127.0.0.1:15000/roots/0
export MOI_IT_CHALLTESTSRV=http://127.0.0.1:8055
export MOI_ACME_SERVER=https://localhost:14000/dir
export MOI_ACME_RESOLVERS=127.0.0.1:8053
export MOI_ACME_WAIT=2s
export MOI_CF_API_URL=http://127.0.0.1:8786/client/v4
VARS
  # the certificate's proof: lego runs moi (the binary cargo built for the tests), which asks the
  # fake Cloudflare API that tests/certificate_it.rs serves on port 8786
  echo "export MOI_EXE=$root/target/debug/moi"
  echo "export MOI_LEGO=$acme_dir/lego"
  echo "export MOI_ACME_CA=$acme_dir/pebble.minica.pem"
  echo "export MOI_IT_IGD=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' moi-it-igd)"
  echo "export MOI_IT_HOMEPAGE_DIR=$homepage/first"
  echo "export MOI_IT_HOMEPAGE_FILE=$homepage/services.yaml"
  echo "export MOI_IT_HOMEPAGE_OWNER_DIR=$homepage/owner"
  echo "export MOI_IT_PROXY_DIR=$proxy_dir"
  echo "export MOI_IT_UPDATES_DIR=$updates_dir"
  echo "export MOI_IT_KUMA_DIR=$kuma_dir"
  echo "export MOI_IT_BESZEL_URL=http://127.0.0.1:8190"
  echo "export MOI_IT_BESZEL_OLDER_URL=http://127.0.0.1:8191"
  echo "export MOI_IT_BESZEL_DIR=$beszel_dir"
  echo "export MOI_IT_BESZEL_AGENT=henrygd/beszel-agent:$BESZEL_VERSION"
  echo "export MOI_IT_BESZEL_NEWER_URL=http://127.0.0.1:8192"
  echo "export MOI_IT_BESZEL_AGENT_OLDER=henrygd/beszel-agent:$beszel_older"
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
  docker rm -f moi-it-kuma moi-it-kuma2 moi-it-postgres moi-it-s3 moi-it-homepage-file moi-it-homepage-owner moi-it-adguard-old moi-adguard >/dev/null 2>&1 || true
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
  docker rm -fv moi-it-registry moi-it-vpn moi-it-guest moi-it-plain >/dev/null 2>&1 || true
  docker network rm moi-it-updates-net moi-it-updates_default >/dev/null 2>&1 || true
  rm -rf "$updates_dir" 2>/dev/null || true
  docker rm -fv moi-it-web moi-it-traefik moi-it-traefik-https moi-it-npm >/dev/null 2>&1 || true
  docker rm -fv moi-it-beszel moi-it-beszel-older moi-it-beszel-newer moi-it-beszel-agent moi-it-beszel-agent-older moi-it-beszel-agent-behind moi-it-beszel-vm >/dev/null 2>&1 || true
  # the sockets in it are root's, in directories anybody may write to
  rm -rf "$beszel_dir" 2>/dev/null || true
  docker rm -fv moi-it-dhcp moi-it-challtestsrv moi-it-pebble moi-it-igd >/dev/null 2>&1 || true
  docker network rm moi-it-proxy moi-it-alerts moi-it-dhcp moi-it-acme moi-it-upnp >/dev/null 2>&1 || true
  rm -rf "$acme_dir"
  rm -rf "$proxy_dir"
  if [[ -f $port_start ]]; then
    sudo -n sysctl -qw net.ipv4.ip_unprivileged_port_start="$(cat "$port_start")" || true
    rm -f "$port_start"
  fi
}

case "${1:-}" in
  up) up ;;
  proxies) proxies ;;
  beszel) beszel ;;
  env) env_vars ;;
  down) down ;;
  *) echo "usage: tests/it/services.sh up|proxies|beszel|env|down" >&2; exit 2 ;;
esac
