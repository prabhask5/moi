#!/usr/bin/env bash
# On the old server, after its backup is safe: what only a real systemd and a real kernel can show —
# the firewall's rollback timer firing by itself. Runs as root inside the throwaway VM (tests/e2e/restore.toml).
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
# only where moi's own rules file is the firewall: with firewalld in charge there is nothing to roll back
if [ "$(firewall_here)" != file ]; then echo "old-server extras: firewalld is in charge, no rules of moi's to roll back"; exit 0; fi

# ------------------------------------------------------------------ the firewall's rollback timer
# A rule is applied "over SSH" and nobody confirms — worse, the session dies with moi in it. The
# timer armed beforehand must put the old rules back on its own.
cp /etc/moi/firewall/rules4.txt /root/rules4.before
sed -i '1i -A INPUT -p tcp --dport 9999 -m comment --comment "moi e2e timer" -j ACCEPT' /etc/moi/firewall/rules4.txt
iptables -S INPUT > /root/input.before
(sleep 900 | SSH_CONNECTION="192.0.2.1 50000 192.0.2.2 22" moi firewall apply > /root/apply.txt 2>&1) &
for _ in $(seq 30); do iptables -S INPUT | grep 'moi e2e timer' >/dev/null && break; sleep 1; done
iptables -S INPUT | grep 'moi e2e timer' >/dev/null            # applied, and waiting for the confirmation
systemctl is-active moi-firewall-rollback.timer       # the way back is armed, outside the session
# meanwhile a change of somebody else's waits for this one to end
status=0; timeout 5 moi firewall apply < /dev/null > /root/other.txt 2>&1 || status=$?
if [ "$status" != 124 ]; then cat /root/other.txt >&2; echo "another change did not wait for the one that runs" >&2; exit 1; fi
pkill -9 -f 'moi firewall apply'                      # the session is cut off: moi dies unconfirmed
pkill -f 'sleep 900' || true
for _ in $(seq 60); do iptables -S INPUT | grep 'moi e2e timer' >/dev/null || break; sleep 2; done
if iptables -S INPUT | grep 'moi e2e timer' >/dev/null; then echo "the rollback timer did not put the rules back" >&2; exit 1; fi
diff <(iptables -S INPUT) /root/input.before          # exactly the rules from before
# back in step: the file as it was, applied at the console
cp /root/rules4.before /etc/moi/firewall/rules4.txt
moi firewall apply
moi firewall status

# --------------------------------------------- a change of moi's started inside another, over SSH
# `moi devbox update` starts the new release, which starts `moi firewall apply` for its rules. Here moi's
# own `systemd-run` stands for that release: it starts the same command, a few processes deep, with an
# environment that a sudo emptied. It must not wait for the lock that the first one holds, and nobody can
# answer it: a port of moi's own parts stays, any other rule is put back at once.
export SSH_CONNECTION="192.0.2.1 50000 192.0.2.2 22"
inside() {
  cat > /usr/local/sbin/systemd-run <<'EOF'
#!/bin/sh
rm -f /usr/local/sbin/systemd-run
sh -c 'env -i PATH="$PATH" SSH_CONNECTION="$SSH_CONNECTION" moi firewall apply < /dev/null > /root/inside.txt 2>&1; echo $? > /root/inside.code; iptables -S INPUT > /root/inside.rules'
exec systemd-run "$@"
EOF
  chmod 755 /usr/local/sbin/systemd-run
  rm -f /root/inside.txt /root/inside.code
  # the outer one is not what is looked at: nobody answers it, so it puts back what it found
  PATH="/usr/local/sbin:$PATH" timeout 100 moi firewall apply < /dev/null > /root/outside.txt 2>&1 || true
  cat /root/inside.txt /root/outside.txt
}
iptables -S INPUT > /root/input.before
sed -i '0,/^-A INPUT /s//-A INPUT -p tcp -m tcp --dport 9998 -m comment --comment "devbox: gateway" -j ACCEPT\n-A INPUT /' /etc/moi/firewall/rules4.txt
inside
[ "$(cat /root/inside.code)" = 0 ]
grep 'dport 9998' /root/inside.rules                  # it stayed
cp /root/rules4.before /etc/moi/firewall/rules4.txt
sed -i '1i -A INPUT -p tcp --dport 9997 -m comment --comment "moi e2e inside" -j ACCEPT' /etc/moi/firewall/rules4.txt
inside
[ "$(cat /root/inside.code)" != 0 ]
grep "change more than the ports of moi's own parts" /root/inside.txt
if grep 'moi e2e inside' /root/inside.rules; then echo "a rule nobody could confirm stayed" >&2; exit 1; fi
unset SSH_CONNECTION
cp /root/rules4.before /etc/moi/firewall/rules4.txt
moi firewall apply < /dev/null
diff <(iptables -S INPUT) /root/input.before
moi firewall status

systemctl is-active moi.service
echo "old-server extras: ok"
