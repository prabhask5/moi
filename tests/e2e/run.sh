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

image_of() {
    case $1 in
        ubuntu) echo images:ubuntu/24.04/cloud ;;
        debian) echo images:debian/13/cloud ;;
        fedora) echo images:fedora/44/cloud ;;
        rocky) echo images:rockylinux/10/cloud ;;
        arch) echo images:archlinux/current/cloud ;;
        opensuse) echo images:opensuse/16.0/cloud ;;
        *) echo "unknown system $1 (ubuntu debian fedora rocky arch opensuse)" >&2; exit 2 ;;
    esac
}

up() {
    # the agent answers once the machine is up
    local answered=0
    for _ in $(seq 180); do
        if sudo incus exec "$1" -- true 2>/dev/null; then answered=1; break; fi
        sleep 5
    done
    if [ "$answered" = 0 ]; then
        # what the machine printed while it started says why
        sudo incus info "$1" || true
        sudo incus console "$1" --show-log | tail -n 120 || true
        echo "$1 did not come up" >&2
        exit 1
    fi
    sudo incus exec "$1" -- sh -c 'command -v cloud-init >/dev/null && cloud-init status --wait || true'
    sudo incus exec "$1" -- systemctl is-system-running --wait || true
}

run_in() {
    local vm=$1 script=$2
    shift 2
    sudo incus file push "$here/lib.sh" "$vm/root/lib.sh" --mode 0644
    sudo incus file push "$here/$script" "$vm/root/$script" --mode 0755
    sudo incus exec "$vm" -- "/root/$script" "$@"
}

launch() {
    local vm=$1 image
    # MOI_E2E_IMAGE: another image of the same system, for trying a release before the table names it
    image=${MOI_E2E_IMAGE:-$(image_of "$2")}
    # Secure Boot off: not every image is signed for it, and nothing here is about the boot loader
    sudo incus init "$image" "$vm" --vm -c limits.cpu=2 -c limits.memory=3GiB -c security.secureboot=false -d root,size=14GiB
    # the agent's files on a disk of their own: a kernel without 9p (Rocky's) finds them nowhere else
    sudo incus config device add "$vm" agent disk source=agent:config
    sudo incus start "$vm"
    up "$vm"
    sudo incus file push "$moi" "$vm/usr/local/bin/moi" --mode 0755
    # the label of its place, as install.sh gives it
    sudo incus exec "$vm" -- sh -c 'command -v restorecon >/dev/null 2>&1 && restorecon /usr/local/bin/moi || true'
    # the system as its installer leaves it; a reboot where that takes one (a new kernel, SELinux's labels)
    for _ in 1 2 3 4 5; do
        code=0
        run_in "$vm" prepare.sh || code=$?
        if [[ $code == 0 ]]; then return; fi
        # 101: it is trying something that takes the agent away for a moment; ask again, without a boot
        if [[ $code == 101 ]]; then sleep 75; up "$vm"; continue; fi
        if [[ $code != 100 ]]; then exit "$code"; fi
        sudo incus restart "$vm" || true
        # SELinux labels the whole disk on the next boot and boots once more by itself
        sleep 60
        up "$vm"
    done
    echo "$vm was not ready after five tries" >&2
    exit 1
}

if ! command -v incus >/dev/null; then
    sudo apt-get update -q
    sudo apt-get install -y -q incus qemu-system-x86 genisoimage
    # genisoimage: Incus builds the disk with the agent's files with it (`agent:config`)
fi
sudo incus admin init --auto
# Docker on the runner drops forwarded packets that are not its own: let the VMs' bridge through
if sudo iptables -S DOCKER-USER >/dev/null 2>&1; then
    sudo iptables -I DOCKER-USER -i incusbr0 -j ACCEPT
    sudo iptables -I DOCKER-USER -o incusbr0 -j ACCEPT
fi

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
