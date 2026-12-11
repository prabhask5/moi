#!/usr/bin/env bash
# The whole of moi on a fresh server, end to end, on two virtual machines (Incus + KVM):
#
#   tests/e2e/whole.sh path/to/static/moi [ubuntu | fedora]
#
# The first machine gets the outside services faked on it (Cloudflare, a mail server, ntfy), an app of
# the owner's behind Traefik, and `moi init` with every group answered yes; every piece is looked at,
# and the server is backed up (tests/e2e/whole-server.sh). The second has only its system, the
# binary, the repository and the same Cloudflare account: `moi restore` rebuilds it
# (tests/e2e/whole-rebuild.sh), it is rebooted, verified, and then `moi uninstall` is run with every
# question answered "remove", which must leave nothing of moi's and change nothing else
# (tests/e2e/whole-after.sh). What this run cannot reach is in ARCHITECTURE.md § The whole.
#
# Made for a CI runner: it installs Incus and creates and deletes VMs named moi-e2e-whole-*.
set -euxo pipefail

moi=$(realpath "$1")
system=${2:-ubuntu}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
began=$SECONDS

# shellcheck source=tests/e2e/vm.sh
. "$here/vm.sh"
vm_host_ready

whole_in() {
    local vm=$1 script=$2
    for file in whole-lib.sh fake-cloudflare.py stand-in-cloudflared.py whole-uninstall.py; do
        sudo incus file push "$here/$file" "$vm/root/$file" --mode 0755
    done
    run_in "$vm" "$script"
}

# ---- the old server: made with everything on, backed up, switched off
launch moi-e2e-whole-old "$system"
whole_in moi-e2e-whole-old whole-server.sh
sudo incus exec moi-e2e-whole-old -- tar -C /srv -cf - repo > "$work/repo.tar"
sudo incus exec moi-e2e-whole-old -- curl -fsS http://127.0.0.1:8787/client/v4/state > "$work/cf-state.json"
for file in screen-76.txt screen-40.txt budget.txt; do
    sudo incus exec moi-e2e-whole-old -- cat "/root/$file" || true
done
sudo incus delete --force moi-e2e-whole-old
made=$SECONDS

# ---- the new one, with the account as the old one left it
launch moi-e2e-whole-new "$system"
sudo incus exec moi-e2e-whole-new -- mkdir -p /srv
sudo incus exec moi-e2e-whole-new -- tar -C /srv -xf - < "$work/repo.tar"
sudo incus file push "$work/cf-state.json" moi-e2e-whole-new/root/cf-state-old.json
whole_in moi-e2e-whole-new whole-rebuild.sh
sudo incus exec moi-e2e-whole-new -- curl -fsS http://127.0.0.1:8787/client/v4/state > "$work/cf-state-now.json"
sudo incus file push "$work/cf-state-now.json" moi-e2e-whole-new/root/cf-state-now.json

# ---- the reboot, then everything back, then moi away
sudo incus restart moi-e2e-whole-new
up moi-e2e-whole-new
sleep 120
whole_in moi-e2e-whole-new whole-after.sh
sudo incus delete --force moi-e2e-whole-new
rm -rf "$work"
echo "the whole ($system): made in $((made - began)) s, rebuilt, verified and removed in $((SECONDS - made)) s; $((SECONDS - began)) s in all"
