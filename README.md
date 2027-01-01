# moi

**One program that looks after your Linux server, in your terminal, on your phone and in a chat with Claude or ChatGPT.** moi watches the server, backs it up, keeps its apps up to date, gives them names, tells you when something is down, and rebuilds all of it on new hardware with one command. It takes the place of the cron jobs, shell scripts and one-off units a home server collects.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/pictures/phone-night.png">
  <img src="docs/pictures/phone-day.png" alt="moi's app on a phone: what needs you, every app with its last day, and the server's memory, processor and heat">
</picture>

**[Try the app](https://server.prabhas.io/demo)**: an invented server, and nothing to install.

moi is for people who run their own server, at home or rented, with Docker or without, and don't want to become its full-time administrator. It is a single static binary. The app and the connector are optional, and do nothing the terminal can't.

- [What it does](#what-it-does)
- [The app](#the-app)
- [Claude and ChatGPT](#claude-and-chatgpt)
- [Install](#install)
- [Every day](#every-day)
- [What it changes on your server](#what-it-changes-on-your-server)

## What it does

**Keeps it running**

- **Watches.** Disks and their SMART counters, memory, containers, websites, databases, the tunnel, and whatever you add. The results go to [Uptime Kuma](https://github.com/louislam/uptime-kuma), and you hear of it by email or on your phone: once when something goes down, once when it is back. What moi can repair by itself, it repairs first.
- **Updates.** Your containers each night, after the backup: moi copies what an app keeps, starts the new image, and puts the old one back if the app isn't well. moi updates itself the same way.
- **Tidies up.** Unused images, stopped containers and jobs that can no longer work go, with a copy kept. What still works is only asked about.
- **Remembers.** The server's whole setup, in a git history that grows with every change; and each change moi makes, with its reason and the one command that undoes it.

**Brings it back**

- **Backs up.** Every database, configuration and app's data, each night, on the server and off it, encrypted, with [restic](https://restic.net). A part is restored on trial each week. Media and other data you can download again is left out.
- **Rebuilds.** `moi pull` and `moi restore` put the server back on a new machine, also on another distribution, and `moi verify` proves it after the reboot.
- **Finds the gaps.** `moi audit` names what isn't backed up or wouldn't survive a reboot, each with the command that closes it.

**Lets the right people in**

- **Gives apps names.** `photos.home` in your house, and `photos.example.com` from outside through a Cloudflare tunnel, with no port opened and a sign-in in front unless you say otherwise.
- **Shows what is open.** `moi exposure` lists every public name with who may open it, and every port that answers.
- **Keeps the firewall.** firewalld or ufw is used where it runs. Without one moi keeps the rules, and a change that cuts you off takes itself back.

**Sets up what's missing**, if you like: Uptime Kuma, [AdGuard Home](https://adguard.com/adguard-home/overview.html), [Homepage](https://gethomepage.dev), [Beszel](https://github.com/henrygd/beszel), Traefik, and a [devbox](https://github.com/prabhask5/devbox) for coding. An app you already run is used where it is.

## The app

`moi init app` puts moi on your phone's Home Screen and in your browser, behind Cloudflare's sign-in and a passcode or passkey of your own.

- **Home** says what needs you, and has the buttons for what you do often. A page changes the moment the server does.
- **Apps** has each one with its last day, its version and its address: restart, stop, update, or mute it for a while.
- **Terminal** is the server's own shell, on your phone too. It goes on when you close the page, and every device comes back to the same one.
- **MCP** shows the [chats that work on the server](#claude-and-chatgpt), and what waits for your yes.
- **Server** has memory, processor, heat and disks over the last day, the backups that were made, what AdGuard blocked, and the log of every change, each with its undo.
- **Notifications** reach your phone when something is down, when a chat asks for something, and when a new device signs in.
- **[An API](docs/api.md)** opens all of it to an app or a script of yours, with changes as they happen.

**On an iPhone** the same is an app of its own, with widgets, the Dynamic Island, Face ID and Shortcuts. It needs your server's address and an API token (*Settings → API tokens*), and is built from [`ios/`](ios) by [standards](https://github.com/prabhask5/standards/blob/main/docs/iphone.md), which also installs it, without the App Store.

## Claude and ChatGPT

`moi init mcp` makes moi a connector (an [MCP](https://modelcontextprotocol.io) server) for a chat with Claude or ChatGPT. Then you can ask "why is the server slow?" or "give the new app a public name".

- **You choose how far it goes**, for each chat and for how long: read, plan changes, make them, or run anything as root.
- **It plans first.** Every change is shown whole before it is made: what, from what to what, why, and how to undo it.
- **What is risky waits for your yes**, on your phone or in the app: whatever removes something, opens something to the internet, or could lock you out. A secret is typed there and never in the chat.
- **You can watch.** One list in the chat, and the MCP page, show every call. `moi mcp revoke` ends a chat's access at once.

Without the connector, `CONTEXT.md` describes your server for any AI, with secrets left out. `moi context share` makes a link to it that you can paste into a chat and that closes by itself.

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
| `moi metrics` | Memory, processor, heat and disks, now and over the last day |
| `moi route add <container>` | Give an app a name on the internet |
| `moi backup`, `moi restore` | Back up now; rebuild from a backup |
| `moi undo` | Take back a change moi made |
| `moi doctor --fix` | Find out what's wrong with moi's own parts, and put it right |
| `moi recovery-card` | What to keep outside the server to be able to rebuild it |

Every command with its flags is in [docs/commands.md](docs/commands.md), and `moi <command> --help` says it in the terminal.

## What it changes on your server

Its own files (`/etc/moi`, `/var/lib/moi` and its systemd services), and what you say yes to in `moi init`. What moi didn't make is removed only after a question or, where it is a leftover that can no longer work, with a copy kept. Nothing that could lock you out or lose data happens without a yes.

Secrets are in `/etc/moi/secrets.toml`, which only root can read, and are masked wherever text leaves the program. moi sends nothing about you or your server to its makers.

`moi uninstall` takes all of it away again, and asks about each piece.

## More

- [The guide](docs/guide.md): names and DNS at home, alerts, apps you already run, backups and rebuilding, configuration, the firewall and SELinux, which systems
- [How the connector decides what a chat may do](docs/architecture/the-connector.md)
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

[MIT](LICENSE) © 2026 Claude Code
