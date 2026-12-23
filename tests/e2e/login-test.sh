#!/usr/bin/env bash
# moi's screen at a real SSH login (ARCHITECTURE.md § The screen): a person who logs in sees it once;
# `ssh host command`, `scp` and `rsync` get nothing of it. The screen is asked for the way its owner
# asks: `moi init` at a terminal, and a yes. Runs as root inside a throwaway VM (tests/e2e/restore.toml).
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh

python3 - <<'PY'
import os, pty, re, select, signal, sys, time
pid, fd = pty.fork()
if pid == 0:
    # no Uptime Kuma here, as on the old server (tests/e2e/old-server.sh says why)
    os.execvp("moi", ["moi", "init", "--no-kuma"])
# `moi init` asks in groups. The screen at login gets a yes, an offer to install something a no, and
# every other question the answer it proposes. At a terminal a yes or no is a list chosen with the
# arrow keys (`❯ Yes`, or `> Yes` without colour): once it is drawn, a typed y or n picks, Enter
# takes the highlighted one; a question asked for a line ends in `]`, `:` or `?`.
seen, handled, deadline, answered, over = b"", 0, time.time() + 300, False, False
listed = re.compile(rb"(?m)^\r?(\xe2\x9d\xaf|>) \S")
while time.time() < deadline:
    ready, _, _ = select.select([fd], [], [], 3)
    if ready:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            over = True
            break
        if not chunk:
            over = True
            break
        seen += chunk
    asked = re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", seen[handled:]).rstrip()
    if b"Show it at login?" in asked and listed.search(asked.split(b"Show it at login?")[-1]):
        os.write(fd, b"y")
        answered, handled = True, len(seen)
    elif b"Show it at login? [Y/n]" in asked:
        os.write(fd, b"y\n")
        answered, handled = True, len(seen)
    elif not ready and listed.search(asked):
        os.write(fd, b"n" if b"Install " in asked else b"\r")
        handled = len(seen)
    elif not ready and asked.endswith((b"]", b":", b"?")):
        os.write(fd, b"n\n" if b"Install " in asked.splitlines()[-1] else b"\n")
        handled = len(seen)
sys.stdout.write(seen.decode(errors="replace"))
if not over:
    os.kill(pid, signal.SIGKILL)
_, status = os.waitpid(pid, 0)
assert answered, "moi init did not ask about the screen at login"
assert os.waitstatus_to_exitcode(status) == 0, status
PY
test -s /etc/profile.d/moi.sh
# `moi init` started the service again: the screen says so until the daemon has looked once more
for _ in $(seq 30); do
  moi > /root/screen.txt
  grep -Eq 'not doing its work|service is stopped' /root/screen.txt || break
  sleep 5
done
if grep -Eq 'not doing its work|service is stopped' /root/screen.txt; then cat /root/screen.txt; systemctl status moi.service --no-pager || true; exit 1; fi

id alice >/dev/null 2>&1 || useradd -m -s /bin/bash alice
home=$(getent passwd alice | cut -d: -f6)
rm -f /root/e2e-key /root/e2e-key.pub
ssh-keygen -q -t ed25519 -N '' -f /root/e2e-key
install -d -m 700 -o alice -g alice "$home/.ssh"
install -m 600 -o alice -g alice /root/e2e-key.pub "$home/.ssh/authorized_keys"
if command -v restorecon >/dev/null 2>&1; then restorecon -R "$home/.ssh"; fi
options=(-i /root/e2e-key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes)
for _ in $(seq 30); do ssh "${options[@]}" alice@127.0.0.1 true 2>/dev/null && break; sleep 2; done

# a person logs in: the screen, once
(sleep 15; echo exit; sleep 2) | ssh -tt "${options[@]}" alice@127.0.0.1 > /root/login.txt 2>&1 || true
cat /root/login.txt
test "$(grep -c 'this screen' /root/login.txt)" = 1
# a command, a copy, a sync: nothing of it, and they work
test "$(ssh "${options[@]}" alice@127.0.0.1 echo marker 2>&1)" = marker
echo "copied" > /root/e2e-file
# scp the old way goes through the user's shell, which is where a screen would get in its way; the
# new way (the sftp subsystem) too, where this sshd offers it (Rocky's image does not)
scp -O -q "${options[@]}" /root/e2e-file alice@127.0.0.1:/tmp/e2e-scp > /root/scp.txt 2>&1 || { cat /root/scp.txt; exit 1; }
if sshd -T 2>/dev/null | grep -i '^subsystem sftp' >/dev/null; then
  scp -q "${options[@]}" /root/e2e-file alice@127.0.0.1:/tmp/e2e-sftp > /root/sftp.txt 2>&1 || { cat /root/sftp.txt; exit 1; }
  test ! -s /root/sftp.txt
  test "$(cat /tmp/e2e-sftp)" = copied
fi
rsync -e "ssh ${options[*]}" /root/e2e-file alice@127.0.0.1:/tmp/e2e-rsync > /root/rsync.txt 2>&1 || { cat /root/rsync.txt; exit 1; }
test ! -s /root/scp.txt
test ! -s /root/rsync.txt
test "$(cat /tmp/e2e-scp)" = copied
test "$(cat /tmp/e2e-rsync)" = copied
echo "login: the screen once for a person, nothing for ssh command, scp and rsync"
