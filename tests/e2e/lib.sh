# shellcheck shell=bash
# What the scripts that run inside the end-to-end VMs share (tests/e2e/run.sh pushes it next to
# them): which system this is, which firewall is in charge of it, and how a program gets installed —
# with the exact commands `moi doctor` shows, so the names table is proven where it is used.
# shellcheck disable=SC1091
. /etc/os-release
export DEBIAN_FRONTEND=noninteractive
case "$ID" in
  ubuntu | debian) manager=apt ;;
  fedora | rocky) manager=dnf ;;
  arch) manager=pacman ;;
  opensuse*) manager=zypper ;;
  *) echo "tests/e2e does not know $ID" >&2; exit 1 ;;
esac

# native <package>...: a package under the name it has here (for what the test itself needs)
# thrice <command>...: a mirror that stalls or is between two states is asked again, twice. The
# second wait is long enough for a mirror to finish syncing: security.ubuntu.com was still between
# two states 80 seconds on (`File has unexpected size … Mirror sync in progress?`, 2026-12-16).
thrice() {
  "$@" || { sleep 30; "$@"; } || { sleep 180; "$@"; }
}

native() {
  case $manager in
    apt) thrice apt-get install -y -q "$@" ;;
    dnf) thrice dnf install -y -q "$@" ;;
    pacman) thrice pacman -S --noconfirm --needed "$@" ;;
    zypper) thrice zypper --non-interactive install "$@" ;;
  esac
}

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

# docker_through_mirror: the VM's Docker pulls Docker Hub's images through Google's copy of it
# first (mirror.gcr.io), falling back to Docker Hub by itself, as the runner's Docker does
# (prabhask5/standards, `setup = ["docker"]`). The VM's Docker is its own and did not have it: its
# pulls failed at Docker Hub's CDN (`failed to copy: httpReadSeeker … production.cloudfront.docker.com`)
# four times in whole-e2e between 2026-12-13 and 12-16, each failing a run of half an hour. It is
# /etc/docker/daemon.json, so `moi restore` brings it to the rebuilt server with the rest of /etc/docker.
docker_through_mirror() {
  python3 - <<'PY'
import json, os
path = "/etc/docker/daemon.json"
conf = json.load(open(path)) if os.path.exists(path) and os.path.getsize(path) else {}
mirrors = conf.get("registry-mirrors", [])
if "https://mirror.gcr.io" not in mirrors:
    conf["registry-mirrors"] = ["https://mirror.gcr.io"] + mirrors
    os.makedirs("/etc/docker", exist_ok=True)
    json.dump(conf, open(path, "w"), indent=2)
PY
  systemctl restart docker
  for _ in $(seq 30); do docker info > /dev/null 2>&1 && return 0; sleep 1; done
  echo "Docker did not come back after its mirror was set"; return 1
}

# The firewall that is in charge here, as this system ships it: firewalld on Fedora, Rocky and
# openSUSE; none on the others, where moi's own rules file is the firewall.
firewall_here() {
  if systemctl is-active --quiet firewalld 2>/dev/null; then echo firewalld; else echo file; fi
}

selinux_here() {
  if [ -e /sys/fs/selinux/enforce ] && [ "$(cat /sys/fs/selinux/enforce)" = 1 ]; then echo enforcing; else echo off; fi
}

# What is running, printed at the start and again once Docker is there: on a rolling system this is
# what a red night is compared with.
versions() {
  echo "---- versions: $PRETTY_NAME"
  echo "kernel   $(uname -r)"
  echo "systemd  $(systemctl --version | head -n 1)"
  echo "selinux  $(selinux_here)$(command -v getenforce >/dev/null 2>&1 && echo " (getenforce: $(getenforce))")"
  if command -v firewall-cmd >/dev/null 2>&1; then echo "firewalld $(firewall-cmd --version 2>/dev/null || echo 'installed, not running')"; fi
  if command -v ufw >/dev/null 2>&1; then echo "ufw      $(ufw version 2>/dev/null | head -n 1)"; fi
  if command -v iptables >/dev/null 2>&1; then echo "iptables $(iptables --version)"; fi
  if command -v nft >/dev/null 2>&1; then echo "nft      $(nft --version)"; fi
  if command -v docker >/dev/null 2>&1; then echo "docker   $(docker version --format '{{.Server.Version}}' 2>/dev/null || docker --version)"; fi
  echo "----"
}

# Containers still reach each other and the internet (after anything was done to the firewall).
# A container reaches another by name (Docker's own DNS), and the outside through the VM's firewall
# and NAT: the page vm.sh serves on the runner, the VM's gateway (not a site on the internet, which
# made this fail when the internet did).
containers_reach() {
  local gw
  docker exec app-web nc -z -w 5 db 5432
  gw=$(ip route show default | awk '/^default/ {print $3; exit}')
  docker exec app-web wget -q -T 20 -O /dev/null "http://$gw:8099/"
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
