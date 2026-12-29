#!/usr/bin/env bash
# Try a public name of moi's against a real Cloudflare account, for an app that runs on this server, and
# take it away again. For the user, by hand, on a server that runs this moi and has nothing at Cloudflare
# yet; CI never runs it (ARCHITECTURE.md § Cloudflare, Tested). Each step is shown and waits for Enter;
# Ctrl-C stops, and `moi route remove <name>` removes what was made up to then.
#
#     scripts/try-cloudflare.sh notes try.example.com
set -euo pipefail

app=${1:?usage: scripts/try-cloudflare.sh <a container> <a host name in your zone that nothing uses, like try.example.com>}
name=${2:?usage: scripts/try-cloudflare.sh <a container> <a host name in your zone that nothing uses, like try.example.com>}

step() {
  printf '\n\033[1m%s\033[0m\n  $ %s\n' "$1" "$2"
  read -r -p "  Enter runs it, s skips: " answer
  if [ "$answer" != s ]; then bash -c "$2" || printf '  (exit %s)\n' "$?"; fi
}

step "1. The name. Expect: the token question with a link (check that the page shows every permission: the tunnel one is the one the link may leave out), your email asked once; then tunnel, connector connected, application, rule, record, in that order." \
  "sudo moi route add $app --name $name"
step "2. What moi has at Cloudflare. Expect: only ✓ lines and 'the API token may do what moi needs'. Compare with the dashboard: one tunnel moi-<server>, one application '$name (moi)', the policy 'Only me (moi)', one CNAME with moi's comment, and nothing else of yours changed." \
  "sudo moi cloudflare status"
step "3. The connector. Expect: active, a user that is not root, no secret on the command line, and its memory." \
  "systemctl status moi-tunnel.service --no-pager | head -12; ps -o user=,rss=,args= -C cloudflared"
step "4. The check. Expect: 'Tunnel up: 4 edge connections'." \
  "sudo moi check tunnel"
step "5. The way in. Open https://$name/ on a phone that is not at home: the sign-in, the PIN by mail, then the app." \
  "sudo moi route test $name"
step "6. A permission taken away: edit the token at Cloudflare and remove 'Access: Apps and Policies', then run this. Expect: that permission named, in Cloudflare's words, and nothing made. Give it back afterwards." \
  "sudo moi cloudflare status"
step "7. Away. Expect: record, rule, application, connector, tunnel, policy removed; the dashboard as before step 1 (the one-time PIN stays if moi switched it on)." \
  "sudo moi route remove $name"
step "8. Nothing left. Expect: 'moi has nothing at Cloudflare'." \
  "sudo moi cloudflare status; systemctl is-active moi-tunnel.service; ls /usr/local/lib/moi /etc/moi/tunnel-token"
