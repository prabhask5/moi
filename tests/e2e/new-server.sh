#!/usr/bin/env bash
# Rebuilds the server on a machine that has nothing but an operating system, the moi binary and the
# backup repository. Runs as root inside a throwaway VM (tests/e2e/restore.toml).
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
crossing=$(crossing_here)

moi doctor | tee /root/doctor-before.txt || [ "${PIPESTATUS[0]}" -eq 1 ]
grep -q 'Tested with moi' /root/doctor-before.txt
through_moi restic

export RESTIC_PASSWORD=fake-e2e-repository-password
bundle=$(moi pull --repository /srv/repo | sed -n 's/^the moi state of .* is downloaded to \(.*\)$/\1/p')
test -d "$bundle"
unset RESTIC_PASSWORD

# the dry run first: it must change nothing
moi restore --bundle "$bundle" --dry-run | tee /root/dry-run.txt
if [ "$crossing" = other ]; then
  # said at the start, before anything is done: what comes back on another system and what does not
  grep -q 'another family of systems' /root/dry-run.txt
  grep -q 'Listed, not installed: the old server.s packages' /root/dry-run.txt
else
  if grep -q 'the old server ran' /root/dry-run.txt; then echo "the same system was taken for another one" >&2; exit 1; fi
fi
test ! -e /opt/services
test ! -e /etc/systemd/system/hello.service
if command -v docker; then exit 1; fi

# the real one. `--yes` takes the phase questions; the firewall takes a typed yes of its own
echo yes | moi restore --bundle "$bundle" --yes | tee /root/restore.txt
versions
ls -la /opt/services/app/mysqldata | head -30
tail -5 /var/lib/moi/restore/restore.log
