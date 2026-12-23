#!/usr/bin/env bash
# ARCHITECTURE.md § Firewalls and SELinux.
# A port opened and closed again in the firewall that is there, with containers running: afterwards the firewall lets in exactly what it let
# in before, sshd's port included, and the containers still reach each other and the internet.
#
#   firewall-test.sh        the firewall this system ships: firewalld, or moi's own rules file
#   firewall-test.sh ufw    Debian and Ubuntu, last thing on a machine: ufw is installed and
#                           switched on as its owner would, and moi then works through it
#
# Runs as root inside a throwaway VM (tests/e2e/restore.toml).
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
kind=${1:-$(firewall_here)}

# what is let in, in the firewall's own words (into a file: a reader that stops early would break
# the pipe of a tool that is still writing)
let_in() {
  case $kind in
    firewalld) firewall-cmd --list-all; firewall-cmd --permanent --list-all ;;
    ufw) ufw show added; ufw status ;;
    file) iptables -S INPUT ;;
  esac
}
open_now() {  # <port> <tcp|udp>: does the running firewall let it in?
  case $kind in
    firewalld) firewall-cmd --query-port "$1/$2" ;;
    ufw) ufw status > /root/open-now.txt; grep -q "^$1/$2 .*ALLOW" /root/open-now.txt ;;
    file) iptables -S INPUT > /root/open-now.txt; grep -q -- "-p $2 .*--dport $1 .*-j ACCEPT" /root/open-now.txt ;;
  esac
}

if [ "$kind" = ufw ]; then
  # the user's own firewall, with rules of their own: one of them for a port moi is asked for too
  native ufw
  iptables -F INPUT
  sed -i 's/^manage = true/manage = false/' /etc/moi/moi.toml
  ufw allow 22/tcp
  ufw allow 9997/tcp
  ufw --force enable
fi

moi firewall status | tee /root/firewall-status.txt
case $kind in
  file) ;;
  *) grep -q "in charge: $kind" /root/firewall-status.txt
     if moi firewall apply > /root/apply.txt 2>&1; then echo "moi applied its rules next to $kind" >&2; exit 1; fi
     grep -q "$kind" /root/apply.txt ;;
esac
let_in > /root/let-in.before

# ---- a port from anywhere
moi firewall open 9999/tcp
open_now 9999 tcp
if [ "$kind" = firewalld ]; then
  # for good and at once, without the reload that would drop Docker's rules
  firewall-cmd --permanent --query-port 9999/tcp
  zone=$(firewall-cmd --get-zone-of-interface "$(ip -o route show default | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -n 1)" || firewall-cmd --get-default-zone)
  moi firewall status > /root/firewall-status.txt
  grep -q "zone $zone" /root/firewall-status.txt
fi
moi firewall status > /root/firewall-status.txt
grep -q '9999' /root/firewall-status.txt
containers_reach
# again: the same, and nothing twice
moi firewall open 9999/tcp
# ---- one from a network only
moi firewall open 9998/udp --from 192.0.2.0/24
let_in > /root/let-in.now
grep -q '192.0.2.0/24' /root/let-in.now
moi firewall open 9998/udp --from 192.0.2.0/24
# ---- a port its owner had opened already is not moi's, opened or closed
if [ "$kind" = ufw ]; then
  moi firewall open 9997/tcp
  moi firewall close 9997/tcp
  open_now 9997 tcp
fi
# ---- closed again: exactly what was let in before, sshd's port with it
moi firewall close 9999/tcp
moi firewall close 9998/udp --from 192.0.2.0/24
if open_now 9999 tcp; then echo "9999/tcp is still open" >&2; exit 1; fi
let_in > /root/let-in.after
diff /root/let-in.before /root/let-in.after
moi firewall status > /root/firewall-status.txt
if grep -q '999[89]' /root/firewall-status.txt; then echo "moi still lists a port it closed" >&2; exit 1; fi
containers_reach
curl -fsS http://127.0.0.1:8080/ > /dev/null
echo "firewall ($kind): opened, closed, nothing else touched"
