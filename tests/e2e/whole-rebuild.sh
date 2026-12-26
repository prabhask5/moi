#!/usr/bin/env bash
# The whole server rebuilt on a machine that has nothing but an operating system, the moi binary, the
# backup repository and the same Cloudflare account (tests/e2e/whole.toml). Runs as root inside a
# throwaway VM.
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
# shellcheck source=tests/e2e/whole-lib.sh
. /root/whole-lib.sh

start_cloudflare /root/cf-state-old.json
through_moi restic
fakes_for_the_daemon

export RESTIC_PASSWORD=fake-e2e-repository-password
bundle=$(moi pull --repository /srv/repo | sed -n 's/^the moi state of .* is downloaded to \(.*\)$/\1/p')
test -d "$bundle"
unset RESTIC_PASSWORD
started=$SECONDS
echo yes | moi restore --bundle "$bundle" --yes 2>&1 | tee /root/restore.txt
echo "moi restore took $((SECONDS - started)) s"
# every stack is back before the reboot; one that is not says why here, where the log still has it
if grep -E 'stack .* did not start' /root/restore.txt; then
  grep -A 3 'docker compose .* exited' /var/lib/moi/restore/restore.log >&2 || true
  exit 1
fi
# the outside services of this machine; they ran on the old one too
start_fakes
# what only the user can do is said again (AdGuard Home's devices were left as they are: none)
# moi's screen at login came back, and the run's summary of changes says so
grep -q -- "- /etc/profile.d/moi.sh: " /root/restore.txt
# the account as the reboot finds it: the fake forgets with this machine's memory
cloudflare_state > /root/cf-state-now.json
