#!/usr/bin/env bash
# The test server (testserver.toml): a fresh server with everything of moi on it, its app and the connector
# included, a phone that is let in and a PIN. What stands in for the services outside starts again with the
# machine. Runs as root inside a throwaway VM; never on a machine anyone cares about.
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
# shellcheck source=tests/e2e/whole-lib.sh
. /root/whole-lib.sh

fresh_server
# what puts a server's crontab back is tried here; Fedora comes without one
command -v crontab > /dev/null || dnf -y -q install cronie
# the stand-in for Cloudflare as a service that keeps its state: the machine is rebooted later
cloudflare_state > /root/cf-state.json
pkill -f fake-cloudflare.py
cat > /etc/systemd/system/fake-cloudflare.service <<UNIT
[Service]
ExecStart=/usr/bin/python3 /root/fake-cloudflare.py 8787 $account $zone $owner_email /root/cf-state.json
ExecStop=/bin/sh -c 'curl -fsS $MOI_CF_API_URL/state > /root/cf-state.now && mv /root/cf-state.now /root/cf-state.json'
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now fake-cloudflare.service
for _ in $(seq 20); do cloudflare_state > /dev/null && break; sleep 1; done

moi_with_everything
moi init app --yes
moi init mcp --yes
systemctl is-active moi.service moi-app.service

# moi's own firewall, where the system brought none that runs
if [ "$(firewall_here)" = file ]; then
  mkdir -p /etc/moi/firewall
  printf -- '-A INPUT %s\n' '-i lo -j ACCEPT' '-m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT' '-i br-+ -j ACCEPT' \
    '-i docker0 -j ACCEPT' '-p icmp -j ACCEPT' '-p udp --dport 68 -j ACCEPT' '-p udp --dport 53 -j ACCEPT' \
    '-p tcp -m multiport --dports 22,53,80,443 -j ACCEPT' '-m comment --comment "moi e2e" -j DROP' > /etc/moi/firewall/rules4.txt
  printf -- '-A INPUT -i lo -j ACCEPT\n' > /etc/moi/firewall/rules6.txt
  printf '\n[firewall]\nmanage = true\nchains = ["INPUT"]\n' >> /etc/moi/moi.toml
  moi firewall apply
fi
# an app with a public name of its own, and the stand-in's service kept as the user's
moi route add notes --name journal --yes
moi keep fake-cloudflare.service

# the phone, let in with a one-time link, and the PIN typed at the terminal
listen=$(python3 /root/phone.py "server.$zone")
for _ in $(seq 30); do curl -fsS "http://$listen/health" > /dev/null && break; sleep 1; done
link=$(moi mcp passkey | grep -o 'https://.*/setup/.*')
python3 -c 'import sys; from phone import Phone; Phone(*sys.argv[1:3], "/root/phone.json").first(sys.argv[3])' "$listen" "https://server.$zone" "$link"
{ sleep 2; echo 402711; sleep 2; echo 402711; sleep 2; } | script -qec 'moi mcp pin' /dev/null | tr -d '\r' | tee /root/pin.txt
grep -q 'The moi PIN is set' /root/pin.txt

# the daemon's first round: the app's name at home is there
for _ in $(seq 60); do moi route list 2>&1 | grep -q 'notes.home' && break; sleep 5; done
moi updates > /dev/null  # what moi keeps up to date from its first look on
moi monitors sync
# a copy off the server, to pull and restore from
moi backup
moi push
# (a job that ran while the setup still wrote its file runs again within two minutes)
for _ in $(seq 30); do moi status > /dev/null && break; sleep 5; done
moi status
