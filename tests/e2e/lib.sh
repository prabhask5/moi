# shellcheck shell=bash
# What the scripts that run inside the end-to-end machines share (restore.toml, whole.toml), on top of
# standards' own (`native`, `thrice`, `firewall_here`, `selinux_here`, `versions`, $SYSTEMS, $OUTSIDE):
# how a program gets installed, with the exact commands `moi doctor` shows, so the names table is proven
# where it is used, and what is asked of a server more than once.
# shellcheck disable=SC1091
. /root/standards.sh

# through_moi <tool>...: a row of moi's names table (docker, restic, iptables, curl, cron), installed
# with the commands moi shows for it on this system
through_moi() {
  moi doctor --json > /root/doctor.json || [ $? -eq 1 ]
  for tool in "$@"; do
    python3 - "$tool" <<'PY' > /root/install.sh
import json, sys
cell = json.load(open("/root/doctor.json"))["packages"][sys.argv[1]]
assert cell is not None, f"{sys.argv[1]} has no package on this system"
print("set -ex")
print("\n".join([] if cell["installed"] else cell["install"]))
PY
    bash /root/install.sh
  done
}

# Containers still reach each other and the internet (after anything was done to the firewall): one
# another by name (Docker's own DNS), and the outside through the machine's firewall and NAT.
containers_reach() {
  docker exec app-web nc -z -w 5 db 5432
  docker exec app-web wget -q -T 20 -O /dev/null "$OUTSIDE"
}

# The server is rebuilt on another system than it ran on: `other`, else `same`.
crossing_here() {
  if [[ $SYSTEMS == *" "* ]]; then echo other; else echo same; fi
}

# SELinux is on and denied nothing that concerns moi (as `moi doctor` reads the audit log).
no_denials() {
  [ "$(selinux_here)" = enforcing ] || return 0
  moi doctor > /root/doctor-selinux.txt || [ $? -eq 1 ]
  grep -q '^SELinux: enforcing' /root/doctor-selinux.txt
  if grep -q '^Denied' /root/doctor-selinux.txt; then
    sed -n '/^SELinux/,$p' /root/doctor-selinux.txt
    echo "SELinux denied something of moi's" >&2
    return 1
  fi
}

# `moi verify`, and when it fails, the kernel's own lines of disk trouble since boot: a storage
# check that fails over the kernel log says only how many, and the device is what tells a disk in
# trouble from a drive that was probed empty.
verify_or_say_why() {
  moi verify && return 0
  journalctl -k -b --no-pager | grep -iE 'i/o error|ext4-fs error|buffer i/o|blk_update_request|medium error|uas_eh|reset superspeed|device offline|xfs ' | tail -n 40 || true
  return 1
}

# A machine that is up between 04:00 and 05:00 tries the moi that was built here, not the one that is
# released: its night never comes. testserver-update.py makes it come by hand.
mkdir -p /etc/systemd/system/moi-update.timer.d
printf '[Timer]\nOnCalendar=\nOnCalendar=2099-01-01\n' > /etc/systemd/system/moi-update.timer.d/e2e.conf
