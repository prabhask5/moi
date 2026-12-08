#!/usr/bin/env bash
# `moi ssh connect` end to end, with nothing faked on the client side: the command moi prints is run
# by another user of this machine (a clean home) with Cloudflare's released cloudflared installed, and
# the real OpenSSH client then logs in through `cloudflared access ssh` and a WebSocket origin to a
# real sshd.
# What stands in for Cloudflare is tests/e2e/ws-bridge.py: TLS, a WebSocket, bytes to sshd. Then
# `moi ssh up` and `down` against this machine's real sshd, with a fake API and a stand-in connector.
#
#   tests/e2e/ssh-client-test.sh path/to/moi        (a CI runner: it uses sudo and creates a user)
set -euxo pipefail

moi=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
name=ssh.moi-e2e.test
work=$(mktemp -d)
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
sudo moi config check > /dev/null

# moi's own look from outside, through a real TLS handshake and a WebSocket server it has never met
MOI_IT=1 MOI_IT_SSH_HOST=$name cargo test --test ssh_it -- --ignored --nocapture

# ---- a computer: another user with a home of its own and a key, as the script would make one
# (not under /home: the CI runner's default ACLs there make every new file group-readable, which
# OpenSSH refuses for a private key)
sudo useradd -m -d /srv/laptop -s /bin/bash laptop
sudo -u laptop -H ssh-keygen -q -t ed25519 -N '' -f /srv/laptop/.ssh/id_ed25519

sudo moi ssh connect | tee "$work/connect.txt"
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

# moi's view of it: the key, and no connector yet
sudo SUDO_USER="$me" moi ssh status > "$work/status.txt" || true
cat "$work/status.txt"
grep -q "keys       1 allowed to log in" "$work/status.txt"

# ---- `moi ssh up` for real on this sshd. Cloudflare's API is tests/e2e/fake-cloudflare.py and the
# connector tests/e2e/stand-in-cloudflared.py (there is no edge to connect to); the name still leads
# to the WebSocket origin above, so moi's own handshake through it is a real one.
account=FAKEaccount0000000000000000000001
tunnel=00000000-0000-4000-8000-00000000e2e0
token=$(printf '{"a":"%s","t":"%s","s":"%s"}' "$account" "$tunnel" "$(head -c 32 /dev/zero | base64 -w0)" | base64 -w0)
python3 "$here/fake-cloudflare.py" 8787 "$account" "$tunnel" moi-e2e.test "$token" > "$work/fake-cloudflare.log" 2>&1 &
for _ in $(seq 20); do curl -fsS http://127.0.0.1:8787/client/v4/state >/dev/null && break; sleep 1; done
printf '[secrets]\ncloudflare_api_token = "FAKEe2eapitoken"\n' | sudo tee /etc/moi/secrets.toml > /dev/null
sudo chmod 600 /etc/moi/secrets.toml
sudo install -m 755 "$here/stand-in-cloudflared.py" /usr/local/sbin/cloudflared
as_owner() { sudo SUDO_USER="$me" MOI_CF_API_URL=http://127.0.0.1:8787/client/v4 "$@"; }

# password logins: `up` turns them off in the real sshd's configuration, past a file that turns them
# on, and `down` removes its file
passwords() { sudo sshd -T | grep -E '^(password|kbdinteractive)authentication ' | sort | tr '\n' ' '; }
printf 'PasswordAuthentication yes\nKbdInteractiveAuthentication yes\n' | sudo tee /etc/ssh/sshd_config.d/01-e2e.conf
test "$(passwords)" = "kbdinteractiveauthentication yes passwordauthentication yes "
as_owner moi ssh up --yes 2>&1 | tee "$work/up.txt"
grep -q "password logins are off: keys only" "$work/up.txt"
test "$(passwords)" = "kbdinteractiveauthentication no passwordauthentication no "
# what `up` made: SSH's own tunnel with its rule, the name pointing at it, the connector's unit
curl -fsS http://127.0.0.1:8787/client/v4/state | tee "$work/cf-state.json"
grep -q '"name": "moi-ssh-ssh.moi-e2e.test"' "$work/cf-state.json"
grep -q '"service": "ssh://localhost:22"' "$work/cf-state.json"
grep -q "\"content\": \"$tunnel.cfargotunnel.com\"" "$work/cf-state.json"
systemctl is-active --quiet cloudflared.service
as_owner moi ssh status | tee "$work/status-up.txt"
# and `down` removes all of it
as_owner moi ssh down
test "$(passwords)" = "kbdinteractiveauthentication yes passwordauthentication yes "
curl -fsS http://127.0.0.1:8787/client/v4/state | tee "$work/cf-state.json"
grep -q '"tunnels": \[\]' "$work/cf-state.json"
grep -q '"records": \[\]' "$work/cf-state.json"
test ! -e /etc/systemd/system/cloudflared.service
sudo rm -f /usr/local/sbin/cloudflared
sudo rm /etc/ssh/sshd_config.d/01-e2e.conf

sudo kill "$(sudo cat "$work/sshd.pid")" || true
echo "ssh client end to end: ok"
