#!/usr/bin/env bash
# On the old server, after its backup is safe: the things that only a real systemd, a real cron and a
# real kernel can show — the firewall's rollback timer firing by itself, and `moi init` removing an
# old cron job, unit and script after approval at a terminal. Runs as root inside the throwaway VM
# (tests/e2e/run.sh, which then reboots it and runs `moi verify`).
set -euxo pipefail

# ------------------------------------------------------------------ the firewall's rollback timer
# A rule is applied "over SSH" and nobody confirms — worse, the session dies with moi in it. The
# timer armed beforehand must put the old rules back on its own.
cp /etc/moi/firewall/rules4.txt /root/rules4.before
sed -i '1i -A INPUT -p tcp --dport 9999 -m comment --comment "moi e2e timer" -j ACCEPT' /etc/moi/firewall/rules4.txt
iptables -S INPUT > /root/input.before
(sleep 900 | SSH_CONNECTION="192.0.2.1 50000 192.0.2.2 22" moi firewall apply > /root/apply.txt 2>&1) &
for _ in $(seq 30); do iptables -S INPUT | grep -q 'moi e2e timer' && break; sleep 1; done
iptables -S INPUT | grep -q 'moi e2e timer'            # applied, and waiting for the confirmation
systemctl is-active moi-firewall-rollback.timer       # the way back is armed, outside the session
pkill -9 -f 'moi firewall apply'                      # the session is cut off: moi dies unconfirmed
pkill -f 'sleep 900' || true
for _ in $(seq 60); do iptables -S INPUT | grep -q 'moi e2e timer' || break; sleep 2; done
if iptables -S INPUT | grep -q 'moi e2e timer'; then echo "the rollback timer did not put the rules back" >&2; exit 1; fi
diff <(iptables -S INPUT) /root/input.before          # exactly the rules from before
# back in step: the file as it was, applied at the console
cp /root/rules4.before /etc/moi/firewall/rules4.txt
moi firewall apply
moi firewall status

# ------------------------------------------------------------------ moi init, on real systemd and cron
# What another way of running the server left: a unit that starts the stacks at boot (moi's boot job
# does that now), and a cron job with its script.
mkdir -p /opt/scripts
printf '#!/bin/sh\ndate > /var/tmp/old-job-ran\n' > /opt/scripts/old-job.sh
chmod 755 /opt/scripts/old-job.sh
echo '* * * * * root /opt/scripts/old-job.sh' > /etc/cron.d/old-job
cat > /etc/systemd/system/old-stacks.service <<'UNIT'
[Unit]
Description=start the stacks
After=docker.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/bin/docker compose --project-directory /opt/services/app up -d

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now old-stacks.service
cp /etc/cron.d/old-job /root/cron.before
cp /etc/systemd/system/old-stacks.service /root/unit.before
docker ps --format '{{.Names}}' | sort > /root/containers.before

# what it would do, changing nothing
moi init --dry-run | tee /root/dry-run.txt
grep -q '/etc/cron.d/old-job' /root/dry-run.txt
grep -q '/etc/systemd/system/old-stacks.service' /root/dry-run.txt
test -e /etc/cron.d/old-job

# --yes sets up and never approves a removal
moi init --yes < /dev/null | tee /root/yes.txt
test -e /etc/cron.d/old-job
test -e /etc/systemd/system/old-stacks.service
test -e /opt/scripts/old-job.sh

# a person at the terminal: Enter at every question, yes to the final list
/root/at-terminal.py 'Type yes=yes' -- moi init | tee /root/init.txt
test ! -e /etc/cron.d/old-job
test ! -e /opt/scripts/old-job.sh
test ! -e /etc/systemd/system/old-stacks.service
if systemctl cat old-stacks.service >/dev/null 2>&1; then echo "systemd still knows the unit" >&2; exit 1; fi
# the copy, readable by root only, holds each of them as it was
archive=$(ls /var/lib/moi/archive/removed-*.tar.gz)
test "$(stat -c '%a' "$archive")" = 600
mkdir /root/removed && tar -C /root/removed -xzf "$archive"
cmp /root/cron.before /root/removed/etc/cron.d/old-job
cmp /root/unit.before /root/removed/etc/systemd/system/old-stacks.service
test -e /root/removed/opt/scripts/old-job.sh
# removing the unit stopped no container, and moi runs
docker ps --format '{{.Names}}' | sort | diff - /root/containers.before
systemctl is-active moi.service
moi firewall status
test -s /var/lib/moi/init-report.txt
journalctl MOI_JOB=init --no-pager | grep -q 'old-job'
# again: nothing is left to offer
moi init --dry-run | tee /root/dry-run-after.txt
if grep -q 'old-job\|old-stacks' /root/dry-run-after.txt; then echo "removed items are offered again" >&2; exit 1; fi
echo "old-server extras: ok"
