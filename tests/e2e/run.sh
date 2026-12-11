#!/usr/bin/env bash
# End-to-end test of backup → restore → reboot → verify, on two real virtual machines (Incus + KVM).
#
#   tests/e2e/run.sh path/to/static/moi [system | system-to-system]
#
# Systems: ubuntu (the default), debian, fedora, rocky, arch, opensuse. With a second one the server
# is rebuilt on another system than it ran on (ubuntu-to-fedora: another family). Each machine is the
# system as its distribution ships it: firewalld and SELinux stay on where they are on
# (tests/e2e/prepare.sh), and nothing is switched off. In each: `moi doctor`, `moi init`, a backup,
# the rebuild, the reboot, `moi verify`, `moi ssh up` against a fake Cloudflare, a port opened and
# closed again in the firewall that is there, containers that still reach each other and the
# internet, and a real SSH login that shows moi's screen once.
#
# Made for a CI runner (the nightly workflow): it installs Incus and creates and deletes VMs named
# moi-e2e-old and moi-e2e-new. Nothing of the machine it runs on is given to moi.
set -euxo pipefail

moi=$(realpath "$1")
# `ubuntu-to-fedora` is `ubuntu fedora` in one word (a CI matrix value)
systems=${2:-ubuntu}
old=${systems%%-to-*}
new=${3:-${systems##*-to-}}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
crossing=same
if [[ $old != "$new" ]]; then crossing=other; fi

# shellcheck source=tests/e2e/vm.sh
. "$here/vm.sh"
vm_host_ready

# ---- the old server: built, backed up, switched off
launch moi-e2e-old "$old"
run_in moi-e2e-old old-server.sh
sudo incus exec moi-e2e-old -- tar -C /srv -cf - repo > "$work/repo.tar"
# with the backup safe: what only a real systemd, cron and kernel can show
run_in moi-e2e-old old-extras.sh
run_in moi-e2e-old firewall-test.sh
run_in moi-e2e-old login-test.sh
# Debian and Ubuntu, last: their owner switches ufw on, and moi works through it
if [[ $old == ubuntu || $old == debian ]]; then run_in moi-e2e-old firewall-test.sh ufw; fi
sudo incus delete --force moi-e2e-old

# ---- the new one: only the repository and the binary
launch moi-e2e-new "$new"
sudo incus exec moi-e2e-new -- mkdir -p /srv
sudo incus exec moi-e2e-new -- tar -C /srv -xf - < "$work/repo.tar"
run_in moi-e2e-new new-server.sh "$crossing"

# ---- the reboot that proves it
sudo incus restart moi-e2e-new
up moi-e2e-new
# containers start, health checks settle, the daemon's own verification runs (boot.verify_after = 1m)
sleep 120
run_in moi-e2e-new verify-rebuilt.sh "$crossing"
run_in moi-e2e-new firewall-test.sh
run_in moi-e2e-new login-test.sh
# on the rebuilt machine: `moi ssh up` with the real cloudflared release and real systemd
sudo incus file push "$here/fake-cloudflare.py" moi-e2e-new/root/fake-cloudflare.py --mode 0755
run_in moi-e2e-new ssh-up-test.sh

selinux=$(sudo incus exec moi-e2e-new -- sh -c 'if [ -e /root/.selinux-not-here ]; then echo "SELinux NOT PROVEN (the image has none)"; elif [ -e /sys/fs/selinux/enforce ]; then echo "SELinux enforcing"; else echo "no SELinux on this system"; fi')
firewall=$(sudo incus exec moi-e2e-new -- sh -c 'systemctl is-active --quiet firewalld && echo firewalld || echo "the rules file of moi"')
sudo incus delete --force moi-e2e-new
rm -rf "$work"
echo "proven on the rebuilt machine: firewall $firewall; $selinux"
echo "end-to-end ($old → $new): rebuilt, rebooted, verified"
