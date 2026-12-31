# The guide

What moi does with your server, piece by piece, and what it asks you on the way. The [README](../README.md) has the short version; every command with its flags is in [commands.md](commands.md).

- [Setting it up](#setting-it-up)
- [Names, and DNS at home](#names-and-dns-at-home)
- [Being told when something is wrong](#being-told-when-something-is-wrong)
- [A page with your apps](#a-page-with-your-apps), and [how the server does over time](#how-the-server-does-over-time)
- [An app you already run](#an-app-you-already-run)
- [Backups, and rebuilding the server](#backups-and-rebuilding-the-server)
- [Configuration and secrets](#configuration-and-secrets)
- [On the terminal](#on-the-terminal)
- [The firewall and SELinux](#the-firewall-and-selinux)
- [Systems](#systems)
- [Removing it](#removing-it)

## Setting it up

`moi init` is how moi is set up and how anything is changed later: you never have to edit a file. Run again, it shows what is set, asks only for what is missing, and changes a group of settings only when you name it. It never overwrites a configuration that exists. What it writes is read off the machine: the disks and mounts to check, the apps it knows (Jellyfin, Immich, Nextcloud and some thirty more) at their own port and health address (one that does not answer during `init` is written as a comment that says why), the other containers Traefik routes to and the databases as probes, Traefik's routers as the public sites, the compose projects running now as what starts at boot, a rule that restarts containers sharing another container's network after it, a rule that resets the network card when it hangs, and the firewall chains that hold rules of yours, with the live rules as moi's rules files, rule for rule, so that nothing changes when moi first applies them. Backups are a commented proposal. `moi init --dry-run` prints the file and writes nothing.

**At login.** `moi init` asks, also on a server that has moi already. After a yes, your shell (bash, zsh, fish) shows moi's screen once per login, and the system's own welcome text, news and advertisements are off; "restart required" stays. `ssh server command`, `scp` and `rsync` are not touched, `touch ~/.hushlogin` turns it off for one user, and `moi uninstall` puts the system's text back.

## Names, and DNS at home

Every container with a web page gets `<name>.home` on your home network by itself, in the reverse proxy that runs (Traefik or Nginx Proxy Manager), or in moi's own Traefik where none does. `moi route add <container>` gives one a public name in your domain at Cloudflare, after your yes: only for you, behind Cloudflare's sign-in, or for anyone. `moi route list` shows every name and whether it works; `moi route test <name>` follows one from outside to its container and says where it stops.

`moi init` installs AdGuard Home where none runs, as the DNS server of your house (one that runs is used where it is: moi signs in with the login you give it once and only adds its two names), with sensible defaults (Quad9 over DNS-over-HTTPS and Cloudflare, DNSSEC, the AdGuard DNS filter, a query log of 90 days, its page on port 8085). Every name that ends in `.home` (your ending) then leads to the server. The server itself keeps asking public DNS servers, so it starts and reaches the internet while AdGuard Home is down. `init` tells you that the house now depends on the server for DNS, and asks how your devices come to use it: your router hands out the server as DNS server (it shows the exact value and checks that a device asks), AdGuard Home hands out the addresses (only when no other DHCP server answers, after showing the range), or not now. A public name that your house should reach directly (DevRex and devbox's editor, made by `moi devbox up`, and an app that serves video, asked by `moi route add`; `--at-home cloudflare` switches it off for a TV that does not like it) gets a certificate from Let's Encrypt, and AdGuard Home answers it with the server's own address: at home, video does not go through Cloudflare. `dev.home` leads to DevRex and `code.home` to the editor.

**Sites that moi did not make.** With Traefik you need not list them: `public_urls = "traefik"` under `[checks.edge]` makes the edge check read Traefik's routers (its file provider and Docker labels) on every run and probe each public name. A `.home` name is tested through the proxy on the server itself, without DNS. An app scaled to zero, or whose containers are stopped, is skipped and named as paused, and checked again once it runs. `paths` sets the path probed on a name whose `/` does not answer 2xx/3xx, `exclude` leaves names out, and `also` adds sites served outside Traefik.

## Being told when something is wrong

`moi init` installs Uptime Kuma where none runs (one that runs is used as it is) and asks how the server should tell you when something is wrong: by email (Resend, Brevo, SMTP2GO, Mailjet, Gmail or any mail server: it fills in the server and says where the key is made), on your phone (moi's app rings it), both, or not now. Each is tested at once, and it asks whether the test arrived. "Not now" means nobody is told, and `moi`, `moi status` and `moi audit` keep saying so. It then offers a watchdog at [healthchecks.io](https://healthchecks.io) for the day the server or Uptime Kuma itself is down, and, if you want one, a plain status page with a public name. `moi monitors test` sends a test again whenever you like. Uptime Kuma tells you once when something goes down and once when it is back, never again in between: what else fails meanwhile is on moi's screen and in `moi status`. When moi repairs something by itself (it restarts a VPN stack, resets a network card that hangs), it repairs first and checks again: you hear of it only when that did not fix it, with what moi tried, and `moi status` and `moi log` show the repairs that worked and why. `moi init` asks for each repair rule whether you would rather hear of every one, with an "up" that says what fixed it.

## A page with your apps

`moi init` asks whether you would like [Homepage](https://gethomepage.dev). After a yes, every app with a name at home has a card on it that opens that name and shows whether its container runs; moi adds a card when an app appears and takes it away ten minutes after the app is gone. If you have a Homepage already, moi uses it as it is and only adds its cards, under a group "Services": your own cards, groups and settings are never changed, and you can move moi's cards wherever you like. If you have none, moi installs one (a pinned version, reading Docker through a proxy that can only read, answering only to the names moi gives it, with the weather only if you name a place). In its `compose.yaml` moi keeps one line, the names it answers to, and says so at the top of the file; the rest is yours. To be without a card for one app: `moi route edit <name> --homepage no`. A no to the question means moi touches no Homepage at all; say it later in `moi init` and moi asks whether the cards it wrote should go.

## How the server does over time

`moi init` offers [Beszel](https://github.com/henrygd/beszel), which shows the server's processor, memory, disks and containers over time (the answer is no unless you say yes). A hub that runs is used where it is when it shares a folder with the server (`/beszel_socket`, as in Beszel's own example) and publishes its port on it; where none runs moi installs its own and makes your login there, with a password it shows you once. Beszel's agent runs on the server as a service of moi's, on a socket only, so no port is opened; it never reads SMART, so no sleeping disk is woken. A devbox shows up beside the server, paused while it sleeps rather than reported down, and `moi devbox up` gives its agent the hub's key. You can also reach Beszel from outside your home under a name of your own, behind Cloudflare's sign-in, for you alone. Alerts stay with Uptime Kuma.

## An app you already run

Uptime Kuma, AdGuard Home, Homepage or Beszel that was on the server before moi is used where it is, as long as it gives moi what it needs: a Beszel hub its port and its socket folder on the server, Uptime Kuma an address that is the same after every boot, Homepage a configuration moi can write, AdGuard Home port 53 for the house. One that does not gets one question, at a terminal in `moi init` or `moi doctor --fix`: replace it with moi's own? It says what does not fit and what that costs, what moi makes again in its own and what cannot be moved. A yes stops and removes the old container first, with the other containers of its Compose project (the question names them), and leaves its data where it is; moi's own takes its place, and the names, cards, monitors and health probes that led to the old one lead to moi's own. A no is remembered and moi works with what the app has. Without a terminal, and with `--yes`, nothing is replaced: moi's screen names the command that asks.

## Backups, and rebuilding the server

What makes the server *that* server: configuration, databases (as dumps), application data, moi's own state. What you declare replaceable under `[data] fungible` — media, downloads, rebuildable VMs — is never backed up and never reported as a gap. `moi backup --dry-run` shows the list.

To rebuild a server elsewhere, follow `moi recovery-card` on the new machine: `moi pull` asks for the repository, its password and keys from the card, `moi restore --dry-run` shows every step of the newest bundle, then `moi restore`. It asks before each phase, formats a disk only after you type `FORMAT` and its name (whatever must be typed is shown in quotes, and another answer is asked about once more instead of counting as a no), and ends with `moi verify` and the reboot that proves the result.

**On another distribution.** `moi restore` says first what that means, then asks. On another family or another major version, containers, data, users, units, moi and devbox come back; packages are listed and not installed, and files in `/etc` that belong to a package stay as the new system has them. Names that differ (`ssh`/`sshd`, `cron`/`crond`, the groups `sudo`/`wheel`) are translated. The old machine's network configuration is kept for reading under `/var/lib/moi/restore/network-old` and never applied.

## Configuration and secrets

One file, `/etc/moi/moi.toml`, which `moi init` and the commands write for you; an empty file is valid and gives snapshots, context and audits only. A feature is switched on by its section. Secrets never go in it: write `"secret:NAME"` and put the value under `[secrets]` in `/etc/moi/secrets.toml` (mode 0600) or in the environment as `MOI_SECRET_NAME`.

```bash
moi config check          # every problem at once, as file:line:col; then the effective config, secrets masked
moi config check --json   # the same for scripts
moi secret set kuma_password                         # change one: typed without echo, mode 0600, comments in the file kept
moi secret set cloudflare_api_token --from-file token # for scripts; or --stdin
moi secret list      # each secret and the settings that use it, or `unused`; references with no value are `missing` (exit 1)
```

You never have to enter a secret beforehand: run in a terminal, each command asks for the ones it needs and does not have (without echo), tries those it can try, and stores them the same way. `moi route add` and `moi devbox up` ask for the Cloudflare API token and say which permissions it needs, `moi monitors sync` for the Kuma login, and the first `moi context share` for its bucket and keys (it writes `[context.share]` itself). Setting the Kuma login tries it and says `Kuma login ok` or why not.

Every key with its default and what it does is in [examples/moi.toml](../examples/moi.toml); a [minimal](../examples/minimal.toml) file and [a full homelab](../examples/homelab.toml) show how the sections go together.

**Where secrets are.** In `/etc/moi/secrets.toml` (root only), never in `moi.toml`, the journal, `CONTEXT.md` or `--json` output — values are masked wherever text leaves the process. The state directory does hold copies of your configuration files as they are; it is root-only, and the off-site bundle is encrypted by restic.

## On the terminal

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`, default `secrets.toml` next to the config), `--json`, `--quiet`.

On a terminal, moi shows what it is doing as it does it: a spinner, a progress bar and the time left for long work, a line on why it takes time, and colour. Piped or redirected it prints plain text; `NO_COLOR=1` turns colour off, `--quiet` the live part, and `MOI_PLAIN=1` both.

Every command needs root except `moi` alone, `completions` and `config path`. Typed without `sudo`, moi starts itself again through `sudo` with the same arguments, so sudo asks for your password and the command runs as if you had typed `moi …`. `MOI_CONFIG`, `MOI_SECRETS` and `MOI_SECRET_*` go along; `MOI_NO_SUDO=1` turns this off.

Exit codes: `0` ok · `1` problems found · `2` error.

`moi completions bash|zsh|fish` prints a completion script.

## The firewall and SELinux

A firewall that runs is used where it is. With firewalld or ufw active, moi does not take over and does not switch it off: `moi firewall apply` says which one is in charge, and what moi needs (devbox's gateway, `moi firewall open 8080/tcp`, optionally `--from 192.168.7.0/24`) is opened in it, for good and at once, without a reload. moi writes down what it opened and closes only that; a port you opened, the SSH port you are connected through included, is never closed by moi. Without either of them moi keeps its own rules file, with the saved copy, the confirmation and the rollback. SELinux stays on: files moi writes get the label of their place, a restore puts labels back, and `moi doctor` shows recent denials that concern moi. moi labels only directories it made itself, never one of yours.

## Systems

Linux with systemd, x86_64 and aarch64. The binary is static. `moi doctor` says what moi makes of the machine it is on, and which of its parts work there, before anything is set up.

| System | Versions tested | Packages | Proven in a whole run |
|---|---|---|---|
| Debian | 13 | apt | the whole run, with moi's rules file; and with ufw in charge |
| Ubuntu | 24.04, 26.04 | apt | the whole run on 24.04, with moi's rules file; and with ufw in charge |
| Fedora | the current release (44) | dnf | the whole run, with firewalld in charge and SELinux enforcing; and as the new machine of a server that ran Ubuntu |
| Rocky Linux | 10 | dnf (restic and pipx come from EPEL, Docker from Docker's repository) | the whole run, with firewalld in charge and SELinux enforcing |
| Arch Linux | rolling | pacman | the whole run, with moi's rules file |
| openSUSE Leap | the current release (16.0) | zypper | the whole run, with firewalld in charge and SELinux enforcing |

*The whole run* is a virtual machine of that system as it ships, with its firewall and SELinux left on: `moi doctor`, `moi init`, a backup, the rebuild on a second machine, the reboot, `moi verify`, the tunnel's connector against a stand-in for Cloudflare, a port opened and closed again in the firewall that is there, containers that still reach each other and the internet afterwards, and an SSH login that shows moi's screen once while `scp`, `rsync` and `ssh host command` get nothing of it. Ubuntu runs after every merge, all of them every night, and a red night opens an issue. A second run, on Ubuntu and Fedora, starts from a fresh machine and switches everything on: `moi init` with every group answered yes against stand-ins for Cloudflare and a mail server, every piece looked at, moi's app used as a phone uses it, the rebuild and the reboot, and `moi uninstall` with every question answered "remove", after which nothing of moi's is left and nothing of yours changed. The test images of Fedora, Rocky Linux and openSUSE come with SELinux off; the run turns it on with the distribution's own policy, as an installed system has it, and its last line says what was enforcing.

*Tested* means that every night moi runs in a container of that system, installs each package it may ever ask for, and compares what it reads (the packages you chose, the ones you hold, who owns a file) with the package manager's own answer. A system built on one of these (Linux Mint, AlmaLinux, Manjaro, …), or another version of one, is treated exactly the same and called **not tested**: moi works there as on its relative, nobody has checked it, and `moi doctor` and `moi init` say so in one sentence. Not every system has a package for everything: Rocky Linux has no Incus in its repositories and gets Docker from Docker's own repository, ZFS is a package only on Ubuntu and (in `contrib`, which you enable yourself) on Debian, and moi says so instead of guessing. `podman-docker`, which answers to the name `docker` on Red Hat systems, is recognised: moi needs Docker itself and says so. On Arch moi installs with `pacman -S` and never refreshes the package lists by themselves; the upgrade stays yours.

Systems that are generated or read-only (Fedora CoreOS and the other OSTree systems, NixOS, TrueNAS, Unraid) are recognised: moi watches and records there, installs nothing, and `moi restore` refuses. On Proxmox VE moi works, and advises a VM for it. Without systemd, `moi init` stops and says so.

## Removing it

`moi uninstall` stops the service, takes the screen at login away and puts systemd-resolved back as it was. Then it asks, one question at a time, about everything moi made outside itself: the names in your proxy, the certificate, what it made at Cloudflare (records, the tunnel, the sign-ins), its R2 buckets (with their size: only the bucket's typed name deletes it), its monitors, notifications and status page in Uptime Kuma, Beszel's agent and relay, its cards in your Homepage and rewrites in your AdGuard Home, the ports it let in through the firewall, and the apps it installed (their containers first, then their data, only for the typed name). Enter keeps each one, and without a terminal everything is kept. Last it asks whether its history and archive in `/var/lib/moi` go too: type the server's name to delete them. Nothing moi did not make is touched.
