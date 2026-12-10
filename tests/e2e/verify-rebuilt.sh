#!/usr/bin/env bash
# After the reboot of the rebuilt machine: everything must have come up on its own.
# Runs as root inside the VM (tests/e2e/run.sh).
set -euxo pipefail
. /root/lib.sh
crossing=${1:-same}
versions

# when it fails over the kernel's log, the log's own lines say what the machine met
moi verify || {
  journalctl -k -b --no-pager | grep -iE 'i/o error|ext4-fs error|buffer i/o|blk_update_request|medium error|uas_eh|reset superspeed|device offline|xfs ' | tail -n 40 || true
  exit 1
}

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
id -nG alice > /root/groups.txt
if getent group sudo >/dev/null; then grep -qw sudo /root/groups.txt; else grep -qw wheel /root/groups.txt; fi
crontab -u alice -l > /root/crontab.txt
grep -q 'moi e2e' /root/crontab.txt
case "$(firewall_here)-$crossing" in
  file-*) iptables -S INPUT > /root/input.txt; grep -q 'moi e2e' /root/input.txt ;;
  # the port moi opened in the old server's firewalld is open in this one, for good
  firewalld-same) firewall-cmd --query-port 8080/tcp; firewall-cmd --permanent --query-port 8080/tcp ;;
  # from moi's rules file to a server where firewalld is in charge: nothing applied, nothing closed,
  # the ports the old rules let in are opened in firewalld after the yes piped in (the restore's only
  # question here), for good; and moi's own setting says it manages no rules here
  firewalld-other)
    grep -q 'firewalld runs on this machine and is in charge' /root/restore.txt
    grep -q '✓ firewalld: ' /root/restore.txt
    grep -q 'firewall.manage = false in /etc/moi/moi.toml' /root/restore.txt
    firewall-cmd --permanent --query-port 8081/tcp
    firewall-cmd --query-port 8081/tcp
    grep -q '^manage = false' /etc/moi/moi.toml
    iptables -S INPUT > /root/input.txt 2>/dev/null || true
    if grep -q 'moi e2e' /root/input.txt; then echo "moi's rules were applied next to firewalld" >&2; exit 1; fi
    ;;
esac
# SELinux: nothing of moi's was denied, and what the restore brought back carries this system's labels
if [ "$(selinux_here)" = enforcing ]; then
  no_denials
  ls -Zd /opt/scripts /etc/systemd/system/hello.service | tee /root/labels.txt
  if grep -q 'unlabeled_t' /root/labels.txt; then echo "restored files without a label" >&2; exit 1; fi
fi
containers_reach
systemctl is-active moi.service
# the daemon verified this boot by itself, and whoever logs in next is told: by moi's screen where
# the owner chose it at login (the choice came back with /etc), else by the login message
if [ -e /etc/profile.d/moi.sh ]; then
  for _ in $(seq 30); do journalctl -u moi.service --no-pager > /root/moi-journal.txt; grep -q 'verify OK' /root/moi-journal.txt && break; sleep 10; done
  grep 'verify' /root/moi-journal.txt
  grep -q 'verify OK' /root/moi-journal.txt
  test ! -e /run/motd.d/50-moi
else
  for _ in $(seq 30); do test -s /run/motd.d/50-moi && break; sleep 10; done
  test -s /run/motd.d/50-moi || { journalctl -u moi.service -b --no-pager | tail -n 60; ls -la /run/motd.d /etc/profile.d || true; }
  cat /run/motd.d/50-moi
fi
