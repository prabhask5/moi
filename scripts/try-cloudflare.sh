#!/usr/bin/env bash
# Try `moi ssh up` against a real Cloudflare account, under a name made for the trial, and take it
# away again. For the owner, by hand, on a server that runs this moi and has no `[ssh]` in its
# moi.toml; CI never runs it (ARCHITECTURE.md § Cloudflare, Tested). Each step is shown and waits
# for Enter; Ctrl-C stops, and `sudo moi ssh down` removes what was made up to then.
#
#     scripts/try-cloudflare.sh ssh-try.example.com
set -euo pipefail

name=${1:?usage: scripts/try-cloudflare.sh <a host name in your zone that nothing uses, like ssh-try.example.com>}

step() {
  printf '\n\033[1m%s\033[0m\n  $ %s\n' "$1" "$2"
  read -r -p "  Enter runs it, s skips: " answer
  if [ "$answer" != s ]; then bash -c "$2" || printf '  (exit %s)\n' "$?"; fi
}

step "1. The plan. Expect: the token question with a link (check that the page shows all seven permissions: the tunnel one is the one the link may leave out), then every step as 'change', nothing made." \
  "sudo moi ssh up --hostname $name --dry-run"
step "2. For real. Expect: your email asked once; tunnel, connector connected, application, rule, record, in that order; '✓ the tunnel answers … behind Cloudflare Access'." \
  "sudo moi ssh up --hostname $name"
step "3. What moi has at Cloudflare. Expect: seven ✓ lines and 'the API token may do what moi needs'. Compare with the dashboard: one tunnel moi-<server>, one application '$name (moi)', the policy 'Only me (moi)', one CNAME with moi's comment, and nothing else of yours changed." \
  "sudo moi cloudflare status"
step "4. The connector. Expect: active, a user that is not root, no secret on the command line, and its memory." \
  "systemctl status moi-tunnel.service --no-pager | head -12; ps -o user=,rss=,args= -C cloudflared"
step "5. The check. Expect: 'SSH tunnel up: 4 edge connections ($name), behind Cloudflare Access'." \
  "sudo moi check ssh; sudo moi ssh status"
step "6. A computer. Paste what this prints on your laptop, then 'ssh <server>' there: a browser opens, the PIN comes by mail, you are in. On a phone, open https://$name/ for the terminal in the browser." \
  "sudo moi ssh connect"
step "7. Again. Expect: 'everything already up to date', nothing asked." \
  "sudo moi ssh up --hostname $name --yes"
step "8. With an empty memory. Expect: again 'everything already up to date' — found by its marks, nothing made twice (look at the dashboard)." \
  "sudo sqlite3 /var/lib/moi/moi.db \"delete from settings where key = 'cloudflare.pieces'\" && sudo moi ssh up --hostname $name --yes"
step "9. A permission taken away: edit the token at Cloudflare and remove 'Access: Apps and Policies', then run this. Expect: that permission named, in Cloudflare's words, and nothing made. Give it back afterwards." \
  "sudo moi cloudflare status"
step "10. Away. Expect: record, rule, application, connector, tunnel, policy removed; the dashboard as before step 2 (the one-time PIN stays if moi switched it on)." \
  "sudo moi ssh down"
step "11. Nothing left. Expect: 'moi has nothing at Cloudflare'." \
  "sudo moi cloudflare status; systemctl is-active moi-tunnel.service; ls /usr/local/lib/moi /etc/moi/tunnel-token"
