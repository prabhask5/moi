#!/usr/bin/env bash
# The real services the integration tests (`MOI_IT=1 cargo test -- --ignored`) talk to, in Docker:
# Uptime Kuma 1.23.17 and 2.x, Postgres 16, an S3-compatible server (CloudServer, which checks
# SigV4, so presigned links are really tested), AdGuard Home v0.107.43, the oldest release moi
# talks to (moi's own AdGuard Home is started by its test, from moi's compose file, in
# MOI_IT_ADGUARD_DIR), and two Homepages: one from the first configuration moi writes, one that has
# only its services.yaml mounted. Prints the MOI_IT_* variables the tests read.
#
#   scripts/it-services.sh up      start them and wait until each answers
#   scripts/it-services.sh env     print the variables (eval "$(scripts/it-services.sh env)")
#   scripts/it-services.sh down    remove them
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
homepage=${TMPDIR:-/tmp}/moi-it-homepage

adguard_old=adguard/adguardhome:v0.107.43
adguard_dir=${MOI_IT_ADGUARD_DIR:-${TMPDIR:-/tmp}/moi-it-adguard}

up() {
  docker run -d --name moi-it-kuma -p 3001:3001 louislam/uptime-kuma:1.23.17 >/dev/null
  # The 2.x line: other columns, other required fields (SQLite chosen up front, so no setup page for it).
  docker run -d --name moi-it-kuma2 -p 3002:3001 -e UPTIME_KUMA_DB_TYPE=sqlite louislam/uptime-kuma:2 >/dev/null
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
  wait_for "Postgres" docker exec moi-it-postgres pg_isready -q -U postgres
  wait_for "the S3 server" bash -c 'curl -s -o /dev/null -w "%{http_code}" http://localhost:8000 | grep -qE "^[1-5]"'
  wait_for "Homepage" curl -fsS -o /dev/null http://localhost:3005/api/services
  wait_for "Homepage with one file" curl -fsS -o /dev/null http://localhost:3004/api/services
  wait_for "AdGuard Home $adguard_old" curl -fsS -o /dev/null http://127.0.0.1:3003/control/install/get_addresses
  # its first-time setup, as its own page does it
  curl -fsS -o /dev/null -X POST -H 'Content-Type: application/json' http://127.0.0.1:3003/control/install/configure \
    -d '{"web":{"ip":"0.0.0.0","port":3000},"dns":{"ip":"0.0.0.0","port":53},"username":"moi","password":"fake-password"}'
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
export MOI_IT_PG_URL=postgres://postgres:fake-password@localhost:5432/postgres
export MOI_IT_S3_ENDPOINT=http://localhost:8000
export MOI_IT_S3_ACCESS_KEY=fakeaccesskey
export MOI_IT_S3_SECRET_KEY=fakesecretkey123
export MOI_IT_HOMEPAGE_URL=http://localhost:3005
export MOI_IT_HOMEPAGE_FILE_URL=http://localhost:3004
export MOI_IT_ADGUARD_OLD_URL=http://127.0.0.1:3003
export MOI_IT_ADGUARD_OLD_DNS=127.0.0.1:5303
VARS
  echo "export MOI_IT_HOMEPAGE_DIR=$homepage/first"
  echo "export MOI_IT_HOMEPAGE_FILE=$homepage/services.yaml"
  # moi's own runs on the host's network, where port 53 of every address is often the system
  # resolver's: its DNS server gets the address of Docker's bridge, which nothing else listens on
  echo "export MOI_IT_ADGUARD_DIR=$adguard_dir"
  echo "export MOI_IT_ADGUARD_DNS=$(docker network inspect bridge -f '{{(index .IPAM.Config 0).Gateway}}')"
}

down() {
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
}

case "${1:-}" in
  up) up ;;
  env) env_vars ;;
  down) down ;;
  *) echo "usage: scripts/it-services.sh up|env|down" >&2; exit 2 ;;
esac
