#!/usr/bin/env bash
# After the reboot of the rebuilt machine: everything must have come up on its own.
# Runs as root inside the VM (tests/e2e/run.sh).
set -euxo pipefail
. /root/lib.sh
crossing=${1:-same}
versions

moi verify

# the row came back through the dump
test "$(docker exec app-db psql -At -U postgres -c 'SELECT v FROM e2e')" = "survives"
# … and so did the MariaDB one, through its own dump and the client the image has
test "$(docker exec app-maria mariadb -uroot -pfake-e2e-maria-password -N -e 'SELECT v FROM e2e.t')" = "survives too"
# the stack, the swarm service, the unit, the person, the firewall
test "$(curl -fsS http://127.0.0.1:8080/)" = "moi e2e"
curl -fsS http://127.0.0.1:8081/ | grep -q Hostname
systemctl is-active hello.service
test "$(id -u alice)" = 1500
# … who may still become root, in the group that means it here, and whose cron job is back
if getent group sudo >/dev/null; then id -nG alice | grep -qw sudo; else id -nG alice | grep -qw wheel; fi
crontab -u alice -l | grep -q 'moi e2e'
case "$(firewall_here)-$crossing" in
  file-*) iptables -S INPUT | grep -q 'moi e2e' ;;
  # the port moi opened in the old server's firewalld is open in this one, for good
  firewalld-same) firewall-cmd --query-port 8080/tcp; firewall-cmd --permanent --query-port 8080/tcp ;;
  # from moi's rules file to a server where firewalld is in charge: nothing applied, nothing closed,
  # and the ports the old rules let in are named
  firewalld-other)
    grep -q 'firewalld runs on this machine and is in charge' /root/restore.txt
    grep -q 'moi firewall open <port>' /root/restore.txt
    if iptables -S INPUT 2>/dev/null | grep -q 'moi e2e'; then echo "moi's rules were applied next to firewalld" >&2; exit 1; fi
    ;;
esac
# SELinux: nothing of moi's was denied, and what the restore brought back carries this system's labels
if [ "$(selinux_here)" = enforcing ]; then
  no_denials
  if ls -Zd /opt/scripts /etc/systemd/system/hello.service | grep -q 'unlabeled_t'; then echo "restored files without a label" >&2; exit 1; fi
fi
containers_reach
systemctl is-active moi.service
# the daemon verified this boot by itself and told the login message
for _ in $(seq 30); do test -s /run/motd.d/50-moi && break; sleep 10; done
cat /run/motd.d/50-moi
