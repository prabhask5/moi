# moi

**One program that looks after your Linux server.** moi watches it, backs it up, keeps its apps up to date, gives them names, tells your phone when something is down, and rebuilds the whole server on new hardware with one command. It takes the place of the cron jobs, shell scripts and one-off units a home server collects.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/pictures/phone-night.png">
  <img src="docs/pictures/phone-day.png" alt="moi's app on a phone: what needs you, every app with its last day, and the server's memory, processor and heat">
</picture>

moi is for people who run their own server, at home or rented, with Docker or without, and don't want to become its full-time administrator. It is a single static binary with a terminal interface. The app in the pictures is optional, and does nothing the terminal can't.

## What it does

- **Watches.** Disks and their SMART counters, memory, containers, websites, databases, the tunnel. The results go to [Uptime Kuma](https://github.com/louislam/uptime-kuma), which writes you an email or rings your phone. What moi can repair by itself, it repairs first.
- **Backs up.** Every database, configuration and app's data, each night, on the server and off it, encrypted, with [restic](https://restic.net). A part is restored on trial each week. Media and other data you can download again is left out.
- **Rebuilds.** `moi pull` and `moi restore` put the server back on a new machine, also on another distribution, and `moi verify` proves it after the reboot.
- **Updates.** Your containers each night, after the backup: moi copies what an app keeps, starts the new image, and puts the old one back if the app isn't well. moi updates itself the same way.
- **Gives apps names.** `photos.home` in your house, and `photos.example.com` from outside through a Cloudflare tunnel, with no port opened and a sign-in in front unless you say otherwise.
- **Remembers.** The server's whole setup, in a git history that grows with every change; and each change moi makes, with its reason and the one command that undoes it.
- **Tidies up.** Unused images, stopped containers and jobs that can no longer work go, with a copy kept. What still works is only asked about.
- **Explains your server to an AI.** `CONTEXT.md` describes the server as it is, with secrets left out. With `moi init mcp`, Claude or ChatGPT can work on the server through moi, as far as you allow: anything risky waits for your yes.
- **Sets up what's missing**, if you like: Uptime Kuma, [AdGuard Home](https://adguard.com/adguard-home/overview.html), [Homepage](https://gethomepage.dev), [Beszel](https://github.com/henrygd/beszel), Traefik, and a [devbox](https://github.com/prabhask5/devbox) for coding. An app you already run is used where it is.

## Install

```bash
curl -fsSL https://get.prabhas.io/moi/install.sh | sh
```

Then run `moi init`. It finds what the server has, asks for the rest one question at a time, and says for each what changes and how to undo it. You never have to edit a file, and you can run it again to change anything. `moi init --dry-run` prints the configuration it would write, and writes nothing.

The [installer](install.sh) downloads the static binary for your CPU from this repository's releases and installs it only if its checksum is the published one. With Rust 1.89 or newer there is `cargo install cestmoi` (then `sudo install -m 755 ~/.cargo/bin/moi /usr/local/bin/moi`, so that the service finds it).

**What you need:** Linux with systemd on x86_64 or aarch64, and root. Debian, Ubuntu, Fedora, Rocky Linux, Arch Linux and openSUSE Leap are [tested every night](docs/guide.md#systems). Everything else is used when it is there: Docker, a domain at Cloudflare for names from outside, a bucket for backups off the server (moi stays inside Cloudflare's free limits).

## Every day

| | |
|---|---|
| `moi` | How the server is, on one screen: problems first, each with the command that helps |
| `moi init [GROUP]` | Set up or change anything: all of it, or one part such as `backup`, `app` or `mcp` |
| `moi log` | Every change moi made, why, and how to undo it |
| `moi audit` | What isn't backed up or wouldn't survive a reboot, each with the command that closes the gap |
| `moi apps`, `moi updates` | Your apps, and what is newer |
| `moi route add <container>` | Give an app a name on the internet |
| `moi backup`, `moi restore` | Back up now; rebuild from a backup |
| `moi doctor --fix` | Find out what's wrong with moi's own parts, and put it right |
| `moi recovery-card` | What to keep outside the server to be able to rebuild it |

Every command with its flags is in [docs/commands.md](docs/commands.md), and `moi <command> --help` says it in the terminal.

`moi init app` puts moi on your phone's Home Screen and in your browser, behind Cloudflare's sign-in and a passcode or passkey of your own. It has [an API](docs/api.md) for apps and scripts of yours.

## What it changes on your server

Its own files (`/etc/moi`, `/var/lib/moi` and its systemd services), and what you say yes to in `moi init`. What moi didn't make is removed only after a question or, where it is a leftover that can no longer work, with a copy kept. Nothing that could lock you out or lose data happens without a yes.

Secrets are in `/etc/moi/secrets.toml`, which only root can read, and are masked wherever text leaves the program. moi sends nothing about you or your server to its makers.

`moi uninstall` takes all of it away again, and asks about each piece.

## More

- [The guide](docs/guide.md): names and DNS at home, alerts, apps you already run, backups and rebuilding, configuration, the firewall and SELinux, which systems
- [Every command](docs/commands.md), and [every setting](examples/moi.toml) with its default ([a small example](examples/minimal.toml), [a whole homelab](examples/homelab.toml))
- [How it works, and why](ARCHITECTURE.md)
- [Reporting a vulnerability](SECURITY.md)

## Work on it

```bash
git clone https://github.com/prabhask5/moi && cd moi
cargo test
```

The tests run on macOS and Linux and never touch the machine they run on: they give moi an invented server to look at. [docs/development.md](docs/development.md) has the setup, how to try moi and its app on that server, and every command; [CONTRIBUTING.md](CONTRIBUTING.md) says how a change gets in.

## License

[MIT](LICENSE) © 2026 Prabhas Kurapati
