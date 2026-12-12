# moi

**One binary that runs your Linux server.** moi watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs your health checks, sets up and keeps the pieces a home server needs, backs up what matters off-site, and rebuilds the entire server on new hardware with one command — then proves the rebuild survives a reboot. `moi uninstall` takes all of it away again, asking about each piece.

It replaces the cron jobs, shell scripts and one-off systemd units a self-hosted server accumulates. You never edit a file: `moi init` asks for everything, and every question has a flag for scripts.

> **Status: 0.9.10, the last step before 1.0.** Released on GitHub (static binaries for x86_64 and aarch64, `.deb`, `.rpm`; `install.sh` takes the latest). Every command is tested in CI against fixture servers, real services and real virtual machines: a fresh server set up with everything on, backed up, rebuilt on a second machine, rebooted, verified and uninstalled again. What changed in each release is in [CHANGELOG.md](CHANGELOG.md).

## What it does

- **Look** — `moi` alone shows the server on one screen: problems first with the command that helps, vitals with their last day, disks, services, what happened lately and what waits for you. After a yes it greets you at login.
- **Set up** — `moi init` finds what runs and asks for the rest: [Uptime Kuma](https://github.com/louislam/uptime-kuma) with alerts by email and to your phone and a status page, [AdGuard Home](https://adguard.com/adguard-home/overview.html) as the house's DNS server, a name at home for every app (`jellyfin.home`) in your proxy, public names behind Cloudflare's sign-in, [Homepage](https://gethomepage.dev) with a card for every app, [Beszel](https://github.com/henrygd/beszel) for how the server does over time, SSH from anywhere through a Cloudflare tunnel. An app that already runs is used where it is; what moi installs is a pinned version in `/opt/services/<name>`.
- **Record** — `moi snapshot` captures Docker (compose, swarm, networks, volumes), systemd, cron, firewall, packages, users, disks and directory layouts, scripts, Incus, and your monitoring setup into a git history. The daemon re-captures within minutes of any change.
- **Context for AI** — `CONTEXT.md` describes the server as it is (secrets redacted) with rules for making safe, reproducible changes; Claude Code on the server reads it automatically.
- **Audit** — what isn't backed up, what a rebuild wouldn't restore, what wouldn't survive a reboot, what data sits on the wrong disk, and what is left over and nobody's (`moi clean`).
- **Health checks** — resources, storage (incl. SMART: counters that rise against each disk's baseline, scheduled self-tests, sleeping disks left asleep), containers/swarm services, HTTP and database checks, edge/public probes, firewall rules, self-healing actions; results pushed to Uptime Kuma, where moi keeps its own monitors and never touches yours.
- **Backups** — dumps every database, backs up configs and app state (never fungible data like media libraries) locally and off-site with restic, into an R2 bucket moi makes for it (`moi cloudflare r2`), behind a guard that keeps the account inside Cloudflare's free limits.
- **Rebuild** — `moi pull` + `moi restore` rebuild the server on new hardware phase by phase, databases first, every piece moi made included, then `moi verify` after a guided reboot. Another distribution works too.

## Install

```bash
curl -fsSL https://get.prabhas.io/moi/install.sh | sh
moi init
```

The installer downloads the static binary for your CPU from the release, checks it against the release's `SHA256SUMS`, and installs nothing if they disagree. `sh -s -- --version X.Y.Z` installs a particular version.

Or with Cargo (Rust 1.89 or newer; the crate is `cestmoi`, the binary `moi`):

```bash
cargo install cestmoi
sudo install -m 755 ~/.cargo/bin/moi /usr/local/bin/moi   # where the service can start it
moi init
```

`moi completions bash|zsh|fish` prints a completion script.

## Commands

| | |
|---|---|
| `moi` | how the server is, at a glance: problems first, then vitals with their last 24 hours, disks, services, what happened lately and what waits for you. Fits the terminal, a phone's too |
| `moi init [GROUP…] [--dry-run] [--yes] [--verbose]` | discover the server, write `/etc/moi/moi.toml`, ask what it cannot read off the machine (the shared Docker network, backups, Uptime Kuma, AdGuard Home, whether you would like Homepage, what names on your home network end in, whether you have a public domain (then it makes the wildcard record `*.<domain>` to moi's tunnel, and never over a record of somebody else's without asking), Beszel, the screen at login), install the service, start moi's daemon where it is stopped (`--no-start` leaves it stopped; a masked one stays masked), and end with the cleanup; run it again to change anything, or name what to change: `moi init beszel` sets up Beszel and nothing else, and names at the end what is still missing elsewhere. It starts with every password and key moi keeps, what each is for, and whether it works, and fixes what this run needs first (for the Cloudflare token: exactly the permissions missing, on the token you have). Each group is a numbered step that ends with one line of what changed; a later run starts with one line for each group, and `--verbose` shows all each holds. `--dry-run` prints the file and writes nothing; `--yes` asks nothing, takes the defaults and the flags (`--network`, `--backup-dir`, `--weekly-clean`, `--login-screen`, `--ending`, `--domain`, `--no-adguard`, `--adguard-user`, `--adguard-password-file`, `--adguard-devices`, `--free-port-53`, `--homepage` or `--no-homepage`) and removes nothing |
| `moi certificate [status\|renew]` | the certificate from Let's Encrypt for the public names your house reaches directly (devbox's editor, an app that serves video): which names, until when, and why the last try failed; `renew` asks now. moi makes it when a name needs it, proves the names through a record at Cloudflare that it makes and removes itself (the API token stays with moi), renews it with a third of its life left and removes it with the last name |
| `moi clean` | what is left over and nobody's (cron jobs and units, marked where they can no longer work, unused images, build cache, stopped containers), with what each costs; removes what you say after a backup, and keeps a copy first |
| `moi doctor [--fix]` | what this system is and which parts of moi work on it; offers to install what is missing. `--fix` does at once what loses nothing and needs no decision (what a part you use lacks, moi's service, SELinux labels on moi's files) and asks before the rest |
| `moi snapshot` · `moi log` · `moi diff` | capture state; every change moi made, by any command or by its service, with what it was before, why, where the old one is kept and how to undo it, next to the snapshots; what changed in a snapshot |
| `moi context` · `moi notes` · `moi audit` | AI context, your notes, gaps |
| `moi check [name]` · `moi check storage --ack [disk]` | run health checks; accept a disk's current SMART counters and failed self-test as its new baseline |
| `moi monitors test` | send a test alert through every place moi's alerts go (the email, the phone), and say which arrived at Uptime Kuma's end and which did not |
| `moi monitors sync [--dry-run]` | Uptime Kuma: make moi's monitors, put them right in place, pause and delete those whose target is gone; ask about a monitor of yours that is in the way (replace it, with a copy kept, or keep it as yours) |
| `moi monitors list` / `manual <name>` / `managed <name>` | every monitor and whose it is; take one of moi's over as yours (tag `manual`), or give one back |
| `moi backup [--dry-run]` · `moi push` · `moi pull` | backups and the state bundle |
| `moi restore` · `moi verify` · `moi recovery-card` | rebuild and prove it; what to keep outside the server to be able to |
| `moi devbox up\|down\|update\|status [--why]\|sleep\|doctor [--fix]\|pair\|password` | set up and run a [devbox](https://github.com/prabhask5/devbox) VM (sleeps when idle, VS Code in the browser, `ssh devbox` with plain OpenSSH, the Rex app on the phone): everything devbox's own host commands do, with the same flags and `--json`, plus moi's firewall, monitors, records and rebuild. `status --why` says why the VM is awake, `sleep` puts it to sleep now (`--if-idle`: only when nothing runs), `pair` lets a phone or computer in, to the devbox, the server or both. `up` installs devbox's release when the server has none (`--release`, `--no-install`), has the gateway listen where your proxy reaches the server, makes the editor's public name as a route of moi's (`moi route`), snapshots an existing VM before changing it, opens the router's SSH port where the router offers UPnP (after a yes; `--router-port`, `--no-router-port`; the daemon keeps it open), and asks at a terminal for what it needs: the domain, the user, the dotfiles and the size of a new VM, a GitHub token (not shown as you type) when it finds none, and whether to set aside a VM of that name that devbox did not make (never with `--yes`). `--ssh-port` and `--http-port` move the gateway's ports, and the firewall rules with them. `--cleanup on|off` sets devbox's cleanup after closed terminals in the VM. `--host-shell` lets the Rex app on your phone reach this server's own shell as `ssh host@<the SSH host>` (`--host-shell-key` is the key the app shows under Copy Public Key, `--host-user` your user on the server), and `--no-host-shell` turns it off again; without these flags each stays as it is. `moi` and `moi status` say when the host shell is on. `down` removes what `up` made and keeps the VM unless you type its name when asked; `update` installs devbox's newest release and goes back if it fails. With a Cloudflare API token (`cloudflare_api_token`, Zone → DNS → Edit) the DNS step is moi's too: `up` makes the SSH host's DNS-only record, the daemon keeps it on your public address, `down` deletes it (`[devbox] dns = "off"` leaves it to your DDNS; a record on that name that is not moi's is shown, and replaced only when you say yes at a terminal — otherwise it stays yours and `up` goes on) |
| `moi devbox ssh keys [add\|pair\|remove]` · `moi devbox ssh connect` · `moi devbox ssh status` · `moi devbox ssh unban` | SSH to the **devbox VM**: the keys let in (list, add one — `add -` reads it from standard input —, pair the phone by a QR code, take one away), the one block to paste on each computer (then `ssh devbox`), how its SSH stands, and `unban` for an address it banned |
| `moi devbox ntfy show\|test\|rotate` | where devbox's pushes to your phone go: how to subscribe, a test push, a new topic |
| `moi ssh up\|status\|connect\|authorize\|confirm\|down` | SSH to **the server itself**: `ssh <server>` from anywhere. `moi ssh up` makes this server's own Cloudflare Tunnel (`moi-<server>`, beside whatever your account has), runs Cloudflare's `cloudflared` in a pinned, checksummed version as the host service `moi-tunnel.service`, puts a Cloudflare Access sign-in in front of `ssh.<your domain>` (only your address, by a one-time PIN, for a month) and only then the tunnel's rule and the DNS record. It asks for one Cloudflare API token (with a link that fills in the permissions) and your email address, once; everything it uses is on Cloudflare's free plan. Something already on the name is shown and replaced only if you say yes; otherwise nothing changes and another name is proposed. `up` also turns sshd's password logins off once a key may log in as you (`[ssh] keys_only = false` keeps them), and `https://<name>/` opens a terminal in the browser (`[ssh] browser = false` leaves that out). One command on each computer (`moi ssh connect` prints it; the computer needs Cloudflare's `cloudflared`); it ends by printing the `moi ssh authorize '…'` line, with that computer's key written out, that lets it in from the server. A change made over the tunnel itself is undone after 5 minutes unless `moi ssh confirm` comes from a new connection. `moi ssh down` removes everything moi made, at Cloudflare and on the server, and puts nothing back |
| `moi route list\|add\|edit\|remove\|test` | names for the apps. Every container with a web page gets `<name>.home` on your home network by itself (the ending is yours to choose in `moi init`; `route edit <name> --off` switches one off, `--name` and `--port` correct one, `--homepage no` keeps its card off Homepage), and `route list` shows every name and says why a container has none. `route add <container>` gives an app a public name in your domain at Cloudflare, only after your yes: it asks for the name, the port, who may open it (only you, after a one-time PIN from Cloudflare Access, or anyone), the health path, the paths that stay open to everybody, blocked paths and only-these paths, and for an app that serves video whether your house reaches it directly (`--at-home direct|cloudflare`) (each has a flag; `--yes` takes the defaults), then makes the sign-in first and the route in your proxy (Traefik or Nginx Proxy Manager) last, so the name is never open on the way, and a monitor in Uptime Kuma. What somebody else set up on the name is shown and replaced only after a yes at a terminal, with a copy kept. `route remove` takes a public name away at once; `route test <name>` follows it from outside to the container (DNS, Cloudflare, the tunnel, Access, the proxy, the container) and says where it stops |
| `moi cloudflare status` | everything moi has at Cloudflare (the tunnel and its connector, rules, records, Access applications and the policy), what is wrong with it and what the API token lacks; the daemon looks once a day and puts its own right |
| `moi cloudflare r2` | moi's own R2 buckets, made with the same token: one for the off-site backups, one for `moi context share`. You make their S3 keys once (moi shows the page and the settings, then tries them); moi refuses to upload before the account reaches Cloudflare's free limits ([what R2 costs](https://developers.cloudflare.com/r2/pricing/)). A bucket you made yourself is never touched: if this server backed up to one, moi asks about it only after a whole backup is in its own, and deletes it only when you type its name. `--backup`, `--context`, `--backup-bucket`, `--context-bucket`, `--keys-from FILE`, `--yes` answer its questions |
| `moi status` · `moi firewall apply\|diff\|status` · `moi firewall open\|close <port>` | the daemon's jobs; the managed firewall chains, or, where firewalld or ufw runs, which firewall is in charge and what moi opened in it; a port let in and closed again in whichever firewall that is |
| `moi uninstall` | remove moi, then ask about each thing it made outside itself (names, Cloudflare's records and tunnel, buckets, monitors, the apps it installed, …); Enter keeps, nothing goes without a terminal |
| `moi completions bash\|zsh\|fish` | shell completion script |
| `moi config check` · `moi config path` | validate `moi.toml` + `secrets.toml`, print the effective config with secrets masked |
| `moi secret set\|list\|unset <name>` | put a secret into `secrets.toml` (typed without echo, `--stdin` or `--from-file`), list which settings use which secret and which are missing, remove one |

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`, default `secrets.toml` next to the config), `--json`, `--quiet`.

On a terminal, moi shows what it is doing as it does it: a spinner, a progress bar and the time left for long work, a line on why it takes time, and colour. Piped or redirected it prints plain text; `NO_COLOR=1` turns colour off, `--quiet` the live part, and `MOI_PLAIN=1` both.

Every command needs root except `moi` alone, `completions` and `config path`. Typed without `sudo`, moi starts itself again through `sudo` with the same arguments, so sudo asks for your password and the command runs as if you had typed `moi …`. `MOI_CONFIG`, `MOI_SECRETS` and `MOI_SECRET_*` go along; `MOI_NO_SUDO=1` turns this off.

Exit codes: `0` ok · `1` problems found · `2` error.

## Quickstart

```bash
moi init              # looks at the server, writes /etc/moi/moi.toml, starts moi.service, takes the first snapshot
moi audit             # what is not backed up, would not survive a reboot, would not be restored
moi context           # /var/lib/moi/state/CONTEXT.md: the whole server in one file for an AI assistant
moi check             # the health checks, once, by hand
moi                        # how the server is, at a glance
moi status            # what the daemon runs and when
```

`moi init` is how moi is set up and how anything is changed later: you never have to edit a file. Run again, it shows what is set, asks only for what is missing, and changes a group of settings only when you name it. It never overwrites a configuration that exists. What it writes is read off the machine: the disks and mounts to check, the apps it knows (Jellyfin, Immich, Nextcloud and some thirty more) at their own port and health address (one that does not answer during `init` is written as a comment that says why), the other containers Traefik routes to and the databases as probes, Traefik's routers as the public sites, the compose projects running now as what starts at boot, a rule that restarts containers sharing another container's network after it, a rule that resets the network card when it hangs, and the firewall chains that hold rules of yours, with the live rules as moi's rules files, rule for rule, so that nothing changes when moi first applies them. Backups are a commented proposal. `moi init --dry-run` prints the file and writes nothing.

**A page with your apps.** `moi init` asks whether you would like [Homepage](https://gethomepage.dev). After a yes, every app with a name at home has a card on it that opens that name and shows whether its container runs; moi adds a card when an app appears and takes it away ten minutes after the app is gone. If you have a Homepage already, moi uses it as it is and only adds its cards, under a group "Services": your own cards, groups and settings are never changed, and you can move moi's cards wherever you like. If you have none, moi installs one (a pinned version, reading Docker through a proxy that can only read, answering only to the names moi gives it, with the weather only if you name a place). In its `compose.yaml` moi keeps one line, the names it answers to, and says so at the top of the file; the rest is yours. To be without a card for one app: `moi route edit <name> --homepage no`. A no to the question means moi touches no Homepage at all; say it later in `moi init` and moi asks whether the cards it wrote should go.

**The house.** `moi init` installs AdGuard Home where none runs, as the DNS server of your house (one that runs is used where it is: moi signs in with the login you give it once and only adds its two names), with sensible defaults (Quad9 over DNS-over-HTTPS and Cloudflare, DNSSEC, the AdGuard DNS filter, a query log of 90 days, its page on port 8085). Every name that ends in `.home` (your ending) then leads to the server. The server itself keeps asking public DNS servers, so it starts and reaches the internet while AdGuard Home is down. `init` tells you that the house now depends on the server for DNS, and asks how your devices come to use it: your router hands out the server as DNS server (it shows the exact value and checks that a device asks), AdGuard Home hands out the addresses (only when no other DHCP server answers, after showing the range), or not now. A public name that your house should reach directly (devbox's editor, made by `moi devbox up`, and an app that serves video, asked by `moi route add`; `--at-home cloudflare` switches it off for a TV that does not like it) gets a certificate from Let's Encrypt, and AdGuard Home answers it with the server's own address: at home, video does not go through Cloudflare. `code.home` leads to the editor. Where your router offers UPnP, `moi devbox up` asks to open its SSH port there and the daemon keeps it open; a port somebody else forwarded is never changed.

**Over time.** `moi init` offers [Beszel](https://github.com/henrygd/beszel), which shows the server's processor, memory, disks and containers over time (the answer is no unless you say yes). A hub that runs is used where it is when it shares a folder with the server (`/beszel_socket`, as in Beszel's own example); otherwise moi installs its own and makes your login there, with a password it shows you once. Beszel's agent runs on the server as a service of moi's, on a socket only, so no port is opened; it never reads SMART, so no sleeping disk is woken. A devbox shows up beside the server, paused while its VM sleeps rather than reported down, and `moi devbox up` gives its agent the hub's key. You can also reach Beszel from outside your home under a name of your own, behind Cloudflare's sign-in, for you alone. Alerts stay with Uptime Kuma.

**Being told.** `moi init` installs Uptime Kuma where none runs (one that runs is used as it is) and asks how the server should tell you when something is wrong: by email (Resend, Brevo, SMTP2GO, Mailjet, Gmail or any mail server: it fills in the server and says where the key is made), on your phone (a push through [ntfy](https://ntfy.sh), with a QR code to subscribe), both, or not now. Each is tested at once, and it asks whether the test arrived. "Not now" means nobody is told, and `moi`, `moi status` and `moi audit` keep saying so. It then offers a watchdog at [healthchecks.io](https://healthchecks.io) for the day the server or Uptime Kuma itself is down, and a plain status page, with a public name if you want one. `moi monitors test` sends a test again whenever you like.

To rebuild a server elsewhere, follow `moi recovery-card` on the new machine: `moi pull` asks for the repository, its password and keys from the card, `moi restore --dry-run` shows every step of the newest bundle, then `moi restore`. It asks before each phase, formats a disk only after you type `FORMAT` and its name, and ends with `moi verify` and the reboot that proves the result.

## Configuration

One file, `/etc/moi/moi.toml`, which `moi init` and the commands write for you; an empty file is valid and gives snapshots, context and audits only. A feature is switched on by its section. Secrets never go in it: write `"secret:NAME"` and put the value under `[secrets]` in `/etc/moi/secrets.toml` (mode 0600) or in the environment as `MOI_SECRET_NAME`.

```bash
moi config check          # every problem at once, as file:line:col; then the effective config, secrets masked
moi config check --json   # the same for scripts
moi secret set kuma_password                         # change one: typed without echo, mode 0600, comments in the file kept
moi secret set cloudflare_api_token --from-file token # for scripts; or --stdin
moi secret list      # each secret and the settings that use it, or `unused`; references with no value are `missing` (exit 1)
```

You never have to enter a secret beforehand: run in a terminal, each command asks for the ones it needs and does not have (without echo), tries those it can try, and stores them the same way. `moi devbox up` and `moi ssh up` ask for the Cloudflare API token and say which permissions it needs, `moi monitors sync` for the Kuma login, and the first `moi context share` for its bucket and keys (it writes `[context.share]` itself). Setting the Kuma login tries it and says `Kuma login ok` or why not.

Every key with its default and what it does is in [examples/moi.toml](examples/moi.toml); a [minimal](examples/minimal.toml) file and [a full homelab](examples/homelab.toml) show how the sections go together.

## Questions

**Does it need Docker, or Uptime Kuma, or restic?** No. Each is used when it is there: without Docker there is nothing of Docker to record, without a `[monitors.kuma]` section nothing is pushed, and restic is needed only for off-site backups.

**What does it change on my server?** Its own files (`/etc/moi`, `/var/lib/moi`, `moi.service`), and what the sections of `moi.toml` say: backups, monitors, heal rules, boot tasks and the firewall act only when configured (`moi init --dry-run` shows the sections it would write); anything destructive asks first and keeps what it replaces.

**Can I see it when I log in?** Yes: `moi init` asks, also on a server that has moi already. After a yes, your shell (bash, zsh, fish) shows moi's screen once per login, and the system's own welcome text, news and advertisements are off; "restart required" stays. `ssh server command`, `scp` and `rsync` are not touched, `touch ~/.hushlogin` turns it off for one user, and `moi uninstall` puts the system's text back.

**Where are my secrets?** In `/etc/moi/secrets.toml` (root only), never in `moi.toml`, the journal, `CONTEXT.md` or `--json` output — values are masked wherever text leaves the process. The state directory does hold copies of your configuration files as they are; it is root-only, and the off-site bundle is encrypted by restic.

**What is backed up?** What makes the server *that* server: configuration, databases (as dumps), application data, moi's own state. What you declare replaceable under `[data] fungible` — media, downloads, rebuildable VMs — is never backed up and never reported as a gap. `moi backup --dry-run` shows the list.

**How do I remove it?** `moi uninstall` stops the service, takes the screen at login away and puts systemd-resolved back as it was. Then it asks, one question at a time, about everything moi made outside itself: the names in your proxy, the certificate, what it made at Cloudflare (records, the tunnel, the sign-ins), its R2 buckets (with their size: only the bucket's typed name deletes it), its monitors, notifications and status page in Uptime Kuma, Beszel's agent and relay, its cards in your Homepage and rewrites in your AdGuard Home, the router's port, the ports it let in through the firewall, and the apps it installed (their containers first, then their data, only for the typed name). Enter keeps each one, and without a terminal everything is kept. Last it asks whether its history and archive in `/var/lib/moi` go too: type the server's name to delete them. Nothing moi did not make is touched.

**Do I have to list my public sites?** Not with Traefik: `public_urls = "traefik"` under `[checks.edge]` makes the edge check read Traefik's routers (its file provider and Docker labels) on every run and probe each public host. A `.home` name is tested through the proxy on the server itself, without DNS. An app scaled to zero, or whose containers are stopped, is skipped and named as paused, and checked again once it runs. `paths` sets the path probed on a host whose `/` does not answer 2xx/3xx, `exclude` leaves hosts out, and `also` adds sites served outside Traefik.

**What about the firewall that is already there, and SELinux?** A firewall that runs is used where it is. With firewalld or ufw active, moi does not take over and does not switch it off: `moi firewall apply` says which one is in charge, and what moi needs (devbox's gateway, `moi firewall open 8080/tcp`, optionally `--from 192.168.7.0/24`) is opened in it, for good and at once, without a reload. moi writes down what it opened and closes only that; a port you opened, the SSH port you are connected through included, is never closed by moi. Without either of them moi keeps its own rules file, with the saved copy, the confirmation and the rollback. SELinux stays on: files moi writes get the label of their place, a restore puts labels back, and `moi doctor` shows recent denials that concern moi. moi labels only directories it made itself, never one of yours.

**Can I rebuild on another distribution?** Yes, and `moi restore` says first what that means, then asks. On another family or another major version, containers, data, users, units, moi and devbox come back; packages are listed and not installed, and files in `/etc` that belong to a package stay as the new system has them. Names that differ (`ssh`/`sshd`, `cron`/`crond`, the groups `sudo`/`wheel`) are translated. The old machine's network configuration is kept for reading under `/var/lib/moi/restore/network-old` and never applied.

**Which systems?** Linux with systemd, x86_64 and aarch64. The binary is static. `moi doctor` says what moi makes of the machine it is on, and which of its parts work there, before anything is set up.

| System | Versions tested | Packages | Proven on a real machine (2026-12-09) |
|---|---|---|---|
| Debian | 13 | apt | the whole run, with moi's rules file; and with ufw in charge |
| Ubuntu | 24.04, 26.04 | apt | the whole run on 24.04, with moi's rules file; and with ufw in charge |
| Fedora | the current release (44) | dnf | the whole run, with firewalld in charge and SELinux enforcing; and as the new machine of a server that ran Ubuntu |
| Rocky Linux | 10 | dnf (restic and pipx come from EPEL, Docker from Docker's repository) | the whole run, with firewalld in charge and SELinux enforcing |
| Arch Linux | rolling | pacman | the whole run, with moi's rules file |
| openSUSE Leap | the current release (16.0) | zypper | the whole run, with firewalld in charge and SELinux enforcing |

*The whole run* is a virtual machine of that system as it ships, with its firewall and SELinux left on: `moi doctor`, `moi init`, a backup, the rebuild on a second machine, the reboot, `moi verify`, `moi ssh up` against a stand-in for Cloudflare, a port opened and closed again in the firewall that is there, containers that still reach each other and the internet afterwards, and an SSH login that shows moi's screen once while `scp`, `rsync` and `ssh host command` get nothing of it. Ubuntu runs on every pull request, all of them every night, and a red night opens an issue. A second run, on Ubuntu and Fedora, starts from a fresh machine and switches everything on: `moi init` with every group answered yes against stand-ins for Cloudflare, a mail server and ntfy, every piece looked at, the rebuild and the reboot, and `moi uninstall` with every question answered "remove", after which nothing of moi's is left and nothing of yours changed. The test images of Fedora, Rocky Linux and openSUSE come with SELinux off; the run turns it on with the distribution's own policy, as an installed system has it, and its last line says what was enforcing.

*Tested* means that every night moi runs in a container of that system, installs each package it may ever ask for, and compares what it reads (the packages you chose, the ones you hold, who owns a file) with the package manager's own answer. A system built on one of these (Linux Mint, AlmaLinux, Manjaro, …), or another version of one, is treated exactly the same and called **not tested**: moi works there as on its relative, nobody has checked it, and `moi doctor` and `moi init` say so in one sentence. Not every system has a package for everything: Rocky Linux has no Incus in its repositories and gets Docker from Docker's own repository, ZFS is a package only on Ubuntu and (in `contrib`, which you enable yourself) on Debian, and moi says so instead of guessing. `podman-docker`, which answers to the name `docker` on Red Hat systems, is recognised: moi needs Docker itself and says so. On Arch moi installs with `pacman -S` and never refreshes the package lists by themselves; the upgrade stays yours.

Systems that are generated or read-only (Fedora CoreOS and the other OSTree systems, NixOS, TrueNAS, Unraid) are recognised: moi watches and records there, installs nothing, and `moi restore` refuses. On Proxmox VE moi works, and advises a VM for it. Without systemd, `moi init` stops and says so.

## Development

```bash
cargo test                                                           # unit and integration tests, on fixture servers only
scripts/ci.sh                                                        # everything CI runs: fmt, clippy, tests, budgets
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check       # run moi against a fixture server instead of this machine
```

Rust stable (1.89 or newer). Tests never touch the machine they run on: every access to the system goes through one trait, and the tests give it a fixture server from `tests/fixtures/hosts/`. [docs/development.md](docs/development.md) has setup and every command; [ARCHITECTURE.md](ARCHITECTURE.md) explains how each area works and why; [CLAUDE.md](CLAUDE.md) holds the rules and how releases are made.

## License

[MIT](LICENSE) © 2026 Claude Code
