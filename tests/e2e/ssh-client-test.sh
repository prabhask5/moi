#!/usr/bin/env bash
# `moi ssh connect` end to end, with nothing faked on the client side: the command moi prints is run
# by another user of this machine (a clean home) with Cloudflare's released cloudflared installed, and
# the real OpenSSH client then logs in through `cloudflared access ssh` and a WebSocket origin to a
# real sshd.
# What stands in for Cloudflare's edge is tests/e2e/ws-bridge.py: TLS, a WebSocket, bytes to sshd.
# Then `moi ssh up` and `down` on this machine's real sshd and systemd, against a fake Cloudflare API.
#
#   tests/e2e/ssh-client-test.sh path/to/moi        (a CI runner: it uses sudo and creates a user)
set -euxo pipefail

moi=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
name=ssh.moi-e2e.test
# under /tmp itself: the other user of this test reads files here, and the temporary directory CI
# hands out is its runner's alone
work=$(mktemp -d /tmp/moi-ssh-client.XXXXXX)
me=$(id -un)

sudo apt-get update -q
sudo apt-get install -y -q openssh-server openssh-client python3-pip curl
# Cloudflare's client, as a computer gets it: their released package
arch=$(dpkg --print-architecture)
curl -fsSL -o "$work/cloudflared.deb" "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-$arch.deb"
sudo dpkg -i "$work/cloudflared.deb"
cloudflared --version
pip install --quiet --break-system-packages websockets || pip install --quiet websockets

# ---- the server: sshd on the loopback, with the system's host keys
sudo ssh-keygen -A
sudo mkdir -p /run/sshd
sudo /usr/sbin/sshd -p 2222 -o ListenAddress=127.0.0.1 -o PasswordAuthentication=no -o PidFile="$work/sshd.pid"

# ---- the way in: a name with a certificate this machine trusts, answering WebSocket on 443
# (a certificate authority and a leaf it signs: a self-signed leaf is refused by rustls, rightly)
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -keyout "$work/ca-key.pem" -out "$work/ca.pem" -subj "/CN=moi e2e test authority" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign"
openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -keyout "$work/key.pem" -out "$work/leaf.csr" -subj "/CN=$name"
printf 'subjectAltName=DNS:%s\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n' "$name" > "$work/leaf.ext"
openssl x509 -req -in "$work/leaf.csr" -CA "$work/ca.pem" -CAkey "$work/ca-key.pem" -CAcreateserial \
  -days 2 -extfile "$work/leaf.ext" -out "$work/cert.pem"
sudo cp "$work/ca.pem" /usr/local/share/ca-certificates/moi-e2e.crt
sudo update-ca-certificates
echo "127.0.0.1 $name" | sudo tee -a /etc/hosts
sudo sysctl -q net.ipv4.ip_unprivileged_port_start=443
python3 "$here/ws-bridge.py" "$work/cert.pem" "$work/key.pem" 443 2222 > "$work/bridge.log" 2>&1 &
up=""
for _ in $(seq 30); do
  # any HTTP answer will do: a plain GET is not a WebSocket handshake
  if [ "$(curl -s -o /dev/null -w '%{http_code}' "https://$name/")" != 000 ]; then up=1; break; fi
  sleep 1
done
if [ -z "$up" ]; then cat "$work/bridge.log"; echo "the WebSocket origin did not come up" >&2; exit 1; fi

# ---- moi on the server
sudo install -m 755 "$moi" /usr/local/bin/moi
sudo mkdir -p /etc/moi
printf '[server]\nname = "e2e"\n\n[ssh]\nhostname = "%s"\nuser = "%s"\n' "$name" "$me" | sudo tee /etc/moi/moi.toml
moi config check > /dev/null

# moi's own look from outside, through a real TLS handshake and a WebSocket server it has never met
MOI_IT=1 MOI_IT_SSH_HOST=$name cargo test --test ssh_it -- --ignored --nocapture

# ---- a computer: another user with a home of its own and a key, as the script would make one
# (not under /home: the CI runner's default ACLs there make every new file group-readable, which
# OpenSSH refuses for a private key)
sudo useradd -m -d /srv/laptop -s /bin/bash laptop
sudo -u laptop -H ssh-keygen -q -t ed25519 -N '' -f /srv/laptop/.ssh/id_ed25519

moi ssh connect | tee "$work/connect.txt"
# the command is everything up to the first empty line
sed '/^$/q' "$work/connect.txt" > "$work/command.sh"
grep -q "HostName $name" "$work/command.sh"
chmod 644 "$work/command.sh"; chmod 755 "$work"

# run on the computer: the block and the pinned host key, nothing else
sudo -u laptop -H bash "$work/command.sh" | tee "$work/first.txt"
grep -q "Done. Connect with: ssh e2e" "$work/first.txt"
sudo -u laptop -H grep -q "StrictHostKeyChecking yes" /srv/laptop/.ssh/config
sudo -u laptop -H grep -q "ProxyCommand /.*/cloudflared access ssh --hostname %h" /srv/laptop/.ssh/config
# what OpenSSH makes of the block, and that none of it reaches another host
sudo -u laptop -H ssh -G e2e > "$work/e2e.txt"
grep -qx "serveraliveinterval 15" "$work/e2e.txt"
grep -qx "sendenv COLORTERM" "$work/e2e.txt"
sudo -u laptop -H ssh -G other.example.com > "$work/other.txt"
grep -qx "serveraliveinterval 0" "$work/other.txt"
# again: still one block
sudo -u laptop -H bash "$work/command.sh" > /dev/null
test "$(sudo -u laptop -H grep -c '^# >>> moi ssh e2e$' /srv/laptop/.ssh/config)" = 1

# the key is not allowed yet: sshd refuses it
if sudo -u laptop -H ssh -o BatchMode=yes -o ConnectTimeout=20 e2e true 2>/dev/null; then
  echo "logged in before the key was authorized" >&2; exit 1
fi
# on the server: allow it, as the hint says
sudo SUDO_USER="$me" moi ssh authorize "$(sudo cat /srv/laptop/.ssh/id_ed25519.pub)" --name e2e-laptop
grep -q "e2e-laptop" "$HOME/.ssh/authorized_keys"
test "$(stat -c '%a %U' "$HOME/.ssh/authorized_keys")" = "600 $me"

# the real client, through cloudflared, the WebSocket and sshd — with the host key moi printed pinned
test "$(sudo -u laptop -H ssh -o BatchMode=yes e2e 'echo through-the-tunnel; id -un')" = "through-the-tunnel
$me"
# a file both ways
head -c 3000000 /dev/urandom > "$work/blob"
sudo -u laptop -H scp -q -o BatchMode=yes "e2e:$work/blob" /srv/laptop/blob
sudo cmp "$work/blob" /srv/laptop/blob

# a host key that is not the pinned one is refused, not learned
sudo -u laptop -H sed -i 's/ ssh-ed25519 .*/ ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE0/' /srv/laptop/.ssh/known_hosts_e2e
if sudo -u laptop -H ssh -o BatchMode=yes -o ConnectTimeout=20 e2e true 2>/dev/null; then
  echo "connected with a host key that was not pinned" >&2; exit 1
fi

# moi's view of it: the keys; there is no tunnel yet
sudo SUDO_USER="$me" moi ssh status | tee "$work/status.txt" || true
grep -q "keys       1 allowed to log in" "$work/status.txt"
grep -q "SSH tunnel down: cloudflared not running" "$work/status.txt"

# ---- `moi ssh up` on this machine's real sshd and real systemd. Cloudflare's API is
# fake-cloudflare.py, and the connector is a stand-in at the place of the pinned program (a tunnel
# that connects needs a real account): it reads the secret systemd hands it and answers on the
# metrics address as cloudflared does. The look from outside goes through the WebSocket origin.
python3 "$here/fake-cloudflare.py" 8787 FAKEaccount0000000000000000000001 moi-e2e.test "web.$me@moi-e2e.test" > "$work/fake-cloudflare.log" 2>&1 &
for _ in $(seq 20); do curl -fsS http://127.0.0.1:8787/client/v4/state >/dev/null && break; sleep 1; done
printf '[secrets]\ncloudflare_api_token = "FAKEe2eapitoken"\n' | sudo tee /etc/moi/secrets.toml > /dev/null
sudo chmod 600 /etc/moi/secrets.toml
up() { sudo SUDO_USER="$me" MOI_CF_API_URL=http://127.0.0.1:8787/client/v4 moi ssh "$@"; }
up up --dry-run | tee "$work/plan.txt"
grep -q 'download cloudflared ' "$work/plan.txt"
program=$(grep -o '/usr/local/lib/moi/cloudflared-[0-9.]*[0-9]' "$work/plan.txt" | head -1)/cloudflared
test "$program" != /cloudflared
sudo mkdir -p "$(dirname "$program")"
sudo tee "$program" > /dev/null <<'PY'
#!/usr/bin/env python3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

args = sys.argv[1:]
host, port = args[args.index("--metrics") + 1].rsplit(":", 1)
# the secret is a credential of the service: readable by its user, and not empty
assert open(args[args.index("--token-file") + 1]).read().strip(), "no secret"


class Ready(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        body = b'{"status":200,"readyConnections":4,"connectorId":"e2e"}'
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


HTTPServer((host, int(port)), Ready).serve_forever()
PY
sudo chmod 755 "$program"

# password logins: `up` turns them off in the real sshd's configuration, past a file that turns them
# on; `down` removes the way in and leaves them off, because nobody said otherwise
passwords() { sudo sshd -T | grep -E '^(password|kbdinteractive)authentication ' | sort | tr '\n' ' '; }
printf 'PasswordAuthentication yes\nKbdInteractiveAuthentication yes\n' | sudo tee /etc/ssh/sshd_config.d/01-e2e.conf
test "$(passwords)" = "kbdinteractiveauthentication yes passwordauthentication yes "
up up --yes | tee "$work/up.txt"
# what changed is summed up at the end, its lines wrapped: read as one line
tr -s ' \n' ' ' < "$work/up.txt" > "$work/up.flat"
grep -q "moi-tunnel.service): none → cloudflared [0-9.]* enabled at boot and running, 4 connections to Cloudflare" "$work/up.flat"
grep -qF "sshd: password logins (/etc/ssh/sshd_config.d/00-moi-keys-only.conf): passwords accepted → keys only, for every user" "$work/up.flat"
grep -qF "an SSH server answers at https://$name/" "$work/up.flat"
test "$(passwords)" = "kbdinteractiveauthentication no passwordauthentication no "
# the service systemd runs: the unit moi wrote, a user that is not root, the secret not in its arguments
systemctl is-active moi-tunnel.service
pid=$(systemctl show -p MainPID --value moi-tunnel.service)
test "$(stat -c '%u' "/proc/$pid")" != 0
if sudo tr '\0' ' ' < "/proc/$pid/cmdline" | grep "$(sudo cat /etc/moi/tunnel-token)" >/dev/null; then echo "the secret is on the command line" >&2; exit 1; fi
# at Cloudflare: the application before the name, one of each
curl -fsS http://127.0.0.1:8787/client/v4/state > "$work/cf.json"
python3 - "$work/cf.json" "$name" <<'PY'
import json, sys
state, name = json.load(open(sys.argv[1]))["result"], sys.argv[2]
assert [a["domain"] for a in state["apps"]] == [name], state["apps"]
assert [r["name"] for r in state["records"]] == [name], state["records"]
writes = [r for r in state["requests"] if not r.startswith("GET") and not r.endswith(" {}")]
app, rule, record = (next(i for i, r in enumerate(writes) if part in r) for part in ("/access/apps", "/configurations", "/dns_records"))
assert app < rule < record, writes
PY
up status | tee "$work/status.txt"
grep -q "SSH tunnel up: 4 edge connections ($name), handshake" "$work/status.txt"
# ---- the terminal in the browser: the address signs in as a second name of this user, whose session lasts.
# Cloudflare's part, the certificate, is a key here; sshd, the login and tmux are real
web=web.$me
getent passwd "$web" | grep "signing in through Cloudflare Access (moi)"
command -v tmux
sudo sshd -t
effective() { sudo sshd -T -C "user=$1,host=localhost,addr=127.0.0.1" | grep '^forcecommand '; }
test "$(effective "$web")" = "forcecommand /bin/sh /etc/ssh/moi-browser-session"
test "$(effective "$me")" = "forcecommand none"
sudo cp /srv/laptop/.ssh/id_ed25519 "$work/web-key"
sudo chown "$me" "$work/web-key"
chmod 600 "$work/web-key"
sudo kill "$(sudo cat "$work/sshd.pid")"
sudo /usr/sbin/sshd -p 2222 -o ListenAddress=127.0.0.1 -o PidFile="$work/sshd.pid"
python3 "$here/browser-session.py" "$web" "$work/web-key" 2222
# every other login is as before
test "$(ssh -i "$work/web-key" -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=no "$me@127.0.0.1" 'echo "plain ${TMUX:-none}"')" = "plain none"
up status | tee "$work/status.txt"
grep -q "  session    the terminal in the browser keeps one since .*waiting for you to come back" "$work/status.txt"

# the fake has no connector of its own to list, so this may find fault: it is shown, not judged
sudo SUDO_USER="$me" MOI_CF_API_URL=http://127.0.0.1:8787/client/v4 moi cloudflare status || true

up down | tee "$work/down.txt"
grep -q "sshd stays on keys only" "$work/down.txt"
# the second name goes though its session still runs, and the session is left to its user
if getent passwd "$web"; then echo "the second name is still there" >&2; exit 1; fi
test ! -e /etc/ssh/moi-browser-session
TMUX= tmux -L moi-browser kill-server
test "$(passwords)" = "kbdinteractiveauthentication no passwordauthentication no "
test ! -e /etc/systemd/system/moi-tunnel.service
test ! -e /etc/moi/tunnel-token
test ! -e /usr/local/lib/moi
curl -fsS http://127.0.0.1:8787/client/v4/state > "$work/cf.json"
grep -q '"records": \[\]' "$work/cf.json"
grep -q '"apps": \[\]' "$work/cf.json"
sudo rm /etc/ssh/sshd_config.d/01-e2e.conf /etc/ssh/sshd_config.d/00-moi-keys-only.conf

sudo kill "$(sudo cat "$work/sshd.pid")" || true
echo "ssh client end to end: ok"
