# moi: architecture

**moi** is a single Rust binary that runs a Linux server's infrastructure: it watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs the health checks, keeps Uptime Kuma in sync, backs up what matters off-site, and rebuilds the whole server on new hardware with one command, proving afterwards that the rebuild survives a reboot. It replaces the pile of cron jobs, shell scripts and one-off systemd units that self-hosted servers accumulate.

Its pillars, in the order they break ties: **never lose identity, never back up the fungible**; **add and remove, never migrate** (moi makes its own thing, then removes the old one; what it did not make goes only after a question, but for what is left over and nobody's, which the daily cleanup removes with a copy kept or a backup that holds it (§ Cleanup); an app that already runs is used where it is); **fast and quiet** (one daemon, no process per check, budgets enforced in CI); **safe by default** (read-only unless told otherwise, destructive actions confirmed, backed up and reversible); **truthful output** (health messages are stable contracts; the context file states only what was observed, with secrets redacted).

This document is how moi works and why: the module map, where moi keeps things on a server, every area in depth with the decisions and their reasons, the test layers, and its limits. The commands are in [docs/commands.md](docs/commands.md); the rules for changing the code in [CLAUDE.md](CLAUDE.md); setup and every developer command in [docs/development.md](docs/development.md); what moi does for its user in [README.md](README.md).

## Contents

- [The system at a glance](#the-system-at-a-glance)
- [Modules](#modules), and [files on a server](#files-on-a-server)
- [How each area behaves, and why](#how-each-area-behaves-and-why): the index of `docs/architecture/`, a file for each area
- [Testing](#testing), and [CI](#ci)
- [Limits](#limits)

## The system at a glance

```
                         ┌──────────────────────── a Linux server (systemd) ─────────────────────────┐
  you ──── moi <cmd> ──▶ │  moi (CLI) ──── /run/moi.sock ────▶ moi daemon (moi.service)               │
                         │                                    scheduler · watchers (Docker events,    │
                         │                                    inotify) · checks · heal · boot tasks · │
                         │                                    backups · firewall                      │
                         │        │ every OS access through host::Host                                │
                         │        ▼                                                                    │
                         │  /proc /sys /etc · Docker Engine API (unix socket) · systemctl · iptables │
                         │  restic · incus · cloudflared · smartctl                                   │
                         │  /var/lib/moi: state/ (git history of the snapshot), moi.db (SQLite)        │
                         └──────┬───────────────┬──────────────┬─────────────────┬──────────────────┘
                                │ push, sync     │ restic        │ presigned links  │ ingress, DNS
                                ▼                ▼               ▼                  ▼
                           Uptime Kuma    S3 / R2 repository  private bucket   Cloudflare API
                         (socket.io, push)  (data + state bundle)
```

**Tech stack:** Rust stable, edition 2024, one crate (`cestmoi` on crates.io, binary `moi`); no async runtime (a daemon loop on a channel, blocking clients with timeouts); its own small HTTP/1.1 client with rustls; gitoxide for the state history, rusqlite (bundled) for `moi.db`; restic for backups; static musl binaries for x86_64 and aarch64. Every dependency and the reason for it is in [§ Security](docs/architecture/security.md) (Dependencies).

## Modules

Single crate, library + thin binary (`src/main.rs` only parses args and calls `cestmoi::cli`).

| Module | Responsibility |
|---|---|
| `cli` | clap definitions, output formatting (human / `--json`), exit codes |
| `elevate` | Running as root without typing `sudo`: which commands need it, and the `sudo` command line that starts moi again (§ Security) |
| `config` | `moi.toml` + `secrets.toml` schema (serde), defaults, validation, `secret:NAME` references |
| `host` | **All system access**: files under a root prefix (replaced whole by `write`, or kept as the same file by `overwrite`), `/proc`, `/sys`, commands, time, sockets, DNS, inotify, sd_notify. `RealHost` and `FixtureHost` (tests). Nothing else touches the OS directly |
| `docker` | Docker Engine API over the unix socket (containers, networks, volumes, services/swarm, events, exec, logs): a small blocking HTTP/1.1 client on a connection from `Host`, payloads as JSON values. No `docker` CLI, no HTTP crate |
| `snapshot` | Collectors (one per area, run in parallel) → normalized files in the state dir; volatile vs stable split. systemd is read here (and by `verify`) through `systemctl` and `journalctl`: no D-Bus dependency |
| `sockets` | Who listens on a port of this machine (`ss -tulpnH`): the process, its systemd unit, and the container whose processes hold a port (for an app on the server's own network) |
| `state` | State dir layout, git history (gitoxide), change summaries, NOTES.md stubs |
| `context` | CONTEXT.md generation + redaction |
| `audit` | Coverage, restorability, reboot survival, disk placement |
| `checks` | Check engine + built-ins (`resources`, `storage`, `services`, `edge`, `backup`, `ssh`) + `custom` scripts; sustained-state store |
| `monitors` | Uptime Kuma (socket.io client over HTTP long-polling, push HTTP, read-only `kuma.db` inventory), healthchecks.io awareness, whose a monitor is, what moi wants, the planner and its application; installing Kuma where none runs (`monitors/install`), where alerts go and their test (`monitors/alerts`), the status page (`monitors/page`) (§ Alerts) |
| `qr` | A QR code for a terminal: the link that sets moi's app up on a phone (§ Alerts) |
| `app` | What moi's app asks and does (§ The app): the state its pages are drawn from (`state`, `apps`, `metrics`), the stream (`live`), the buttons (`acts`), who is signed in and what rings (`devices`, `push`, `alerts`), and the shell of its Terminal as a service of its own (`terminal`, `session`, `ws`) |
| `web` | The app's files, built in, with their address, their headers and the page's policy (§ The app, The files) |
| `mcp` | The connector (§ The connector): tiers, plans, grants, approvals and windows, the tools and the cards in a chat; the front door it shares with the app (`serve`, `app`, `http`), the passcode's and the passkeys' proofs (`auth`, `webauthn`) |
| `backup` | DB dump discovery/execution, volume/path selection, local archive, restic driver, R2 free-tier guard, retention |
| `bundle` | State bundle (stored as a tagged restic snapshot), bootstrap |
| `restore` | Phases, interactive storage mapping, DB import, verify + reboot expectations |
| `firewall` | The managed chains: rules files, atomic apply (`iptables-restore --noflush`), save and roll back, drift status |
| `firewall::ports` | Who is in charge of the firewall (firewalld, ufw, moi, nobody) and the one interface for letting a port in: `file` (moi's rules file), `firewalld`, `ufw` (§ Firewalls and SELinux) |
| `selinux` | SELinux: the mode, labels after a restore, the helper for containers' volumes, the denials `doctor` shows; `host::label` gives what moi writes the label of its place |
| `system` | The system moi is on (§ The system): distribution, family and whether it is tested (`/etc/os-release`), the kind of machine (generated systems, Proxmox VE, no systemd); the package manager interface with apt, dnf, pacman and zypper (`system/packages`), what a tool's package is called (`system/names`), which parts of moi work here (`system/parts`), the directories the system made that no package names (`system/made`) |
| `apps` | The apps moi knows: one table (images, name, port, health path, …) and the lookup by image. Data, not code for each app (§ Config) |
| `init` | Discovery, the sections read off the machine (`init/observed`), the first configuration, installing and removing `moi.service`; the groups of questions (`init/groups`), `moi.toml` changed as text (`init/edit`), where every key comes from (`init/keys`) (§ Init) |
| `network` | The shared Docker network: finding it, connecting to it, keeping the proxy and the named containers on it (§ The shared network) |
| `clean` | What is left over and nobody's: the look (`clean/files`, `clean/docker`), whether a job can still work (`clean/works`), how each thing goes, the archive, the removal, the cleanup of the daily job, `moi keep`; `clean/held`: what holds data is handed to the next off-site upload and removed only once that upload holds it (§ Cleanup) |
| `archive` | What moi kept before it removed or replaced something: the list, `moi archive clean`, and the daily job's own clearing by age and size (§ The archive) |
| `typed` | A word that must be typed before something that cannot be undone: shown in quotes, and asked for once more after another answer (§ How moi talks, What must be typed) |
| `heal` | Heal rule actions (network connect, restart sequence, run), cooldowns and reports; fired by the services check and by the daemon's triggers |
| `daemon` | The service loop (threads and a channel, no async runtime): scheduler, watchers (docker events, inotify), heal triggers, boot tasks, IPC socket `/run/moi.sock`, sd_notify + watchdog |
| `devbox` | `moi devbox`: the `Host` → `devbox_core::system::System` adapter, `run` (devbox's commands as `moi devbox`), moi's part of `up` (DNS record, "Devbox Updates" monitor), moi's firewall manager for devbox's rules, the devbox snapshot collector, context block, monitor rows and restore phase. Every command's flow is devbox's own, `devbox_core::commands` (§ devbox) |
| `cloudflare` | The Cloudflare API client, the one token and its trial, this server's tunnel and its connector service, and the pieces moi keeps there (rule, record, Access application, policy); `moi cloudflare status` and the daemon's daily look (§ Cloudflare); `cloudflare::rivals`: other programs that keep a record moi takes, and records put back; `cloudflare::reach`: the Worker that tries a port from outside; `cloudflare::r2`: moi's two buckets, their keys, the free-limit guard and the bucket a server used before (§ Buckets) |
| `pinned` | A pinned program: a release binary in one version with its checksum, in moi's own directory (§ Cloudflare, The program) |
| `ssh` | `moi ssh`: the plan and apply of `up` over the pieces of `cloudflare`, sshd (keys only), the rollback timer, `down`, `connect`, `authorize`, the `ssh` check, collector, context block, monitor row and restore phase (§ SSH) |
| `homepage` | Homepage (gethomepage.dev): finding a running one by its image, the cards of its `services.yaml` read and changed as text (`homepage/services`), the files of a new install (`homepage/first`) and the install itself (`homepage/install`), the cards moi keeps for the names at home (`homepage/cards`; § Homepage, § Homepage cards) |
| `adguard` | AdGuard Home as a building block, used by the house: finding one that runs, the compose file and first-time setup of moi's own, signing in once, rewrites, one DNS question over TCP (`adguard/dns`), DHCP that is never switched on beside another server (§ AdGuard Home) |
| `house` | The house (§ The house): AdGuard Home's answers for the names at home, the server's own DNS servers, the editor's name at home, the daemon's job `house`; `init/adguard` is `init`'s group for it |
| `certificate` | The certificate for the names answered at home: lego (pinned), the proof in DNS made by moi, renewal, the CAA records (§ The house) |
| `lan` | Where the server stands on the home network: its address, card, router and network, from `ip route` |
| `dhcp` | Whether another DHCP server answers on a network: moi's own discover and the offers to it, before AdGuard Home hands out addresses (§ The house) |
| `upnp` | The router's port mappings over UPnP (IGD): finding the router, reading, making and taking away one mapping; `devbox/router` keeps devbox's port with it |
| `beszel` | Beszel: the hub's API (`beszel/hub`), moi's own hub or one that runs (`beszel/install`), the agent on the server as a pinned service of the server's own (`beszel/agent`), the relay to the devbox's agent (`beszel/relay`), and `keep`, the one look that `init`, `devbox up`, `restore` and the daemon's `metrics` job share (§ Beszel) |
| `screen` | What `moi` alone and the login show: the facts the daemon writes, the live numbers, the drawing, the login hook (§ The screen) |
| `ui` | devbox's `devbox_core::ui`, re-exported: how a command looks on a terminal: colour, a live region with a spinner, progress bars, the time left and plain-words explanations; never changes plain output (§ The terminal) |
| `log` | Structured journal entries under systemd (native protocol via `Host`), stderr lines otherwise; masks known secrets |
| `net` | Outbound HTTP(S): a blocking HTTP/1.1 client over connections from `Host`, TLS by rustls with the system CA bundle; the staged probe (DNS → TCP → TLS → HTTP, each timed) |
| `proxy` | Routes in the reverse proxy that already runs: which proxy there is, every name it answers for and whose each is, moi's own routes made, changed and removed. One interface, two implementations: Traefik (one file of moi's in the watched directory) and Nginx Proxy Manager (its API). A building block for `moi route` (§ Proxy routes) |
| `routes` | The names of the apps: one on the LAN for every container with a page, kept by the daemon (`routes/lan`); public names made, changed and removed in an order that never leaves one open (`routes/public`); a name followed from outside to its container (`routes/test`); `moi route` (§ Routes) |
| `redact` | One place for secret detection and masking (env keys, URLs with credentials, tokens, hc-ping keys) |

### Files on a server

| Path | What |
|---|---|
| `/usr/bin/moi` (packages) or `/usr/local/bin/moi` (installer) | the binary |
| `/etc/moi/moi.toml` | config (0644) |
| `/etc/moi/secrets.toml` | secrets (0600, root) |
| `/var/lib/moi/state/` | git repo: `snapshot/` (stable), `NOTES.md`; `volatile/`, `CONTEXT.md`, `audit.md` are git-ignored |
| `/var/lib/moi/moi.db` | SQLite: check state, sustained counters, monitor bindings (check → Kuma id + push token), heal cooldowns, schedule last-runs, the names moi keeps (§ Routes) |
| `/var/lib/moi/expect.json` | what should be running: what the last snapshot saw, frozen from a boot until that boot is verified |
| `/var/lib/moi/archive/` | a copy of what moi replaced or removed (firewall rules before an apply, pruned monitors, what an `ssh up` over the tunnel replaced, and under `routes/` what a public name replaced at Cloudflare or in the proxy, what the cleanup removed that is not data); it clears itself by age and size (§ The archive) |
| `/var/lib/moi/held/` | while the cleanup waits for a backup: the export of a stopped container or VM that is nobody's, which the next off-site upload takes along; it goes when the thing does (§ Cleanup, Data) |
| `/run/moi.sock` | daemon IPC |
| `/run/moi/screen.json` | what the daemon knows for the screen (0644, masked; § The screen) |
| `/etc/profile.d/moi.sh`, `/etc/fish/conf.d/moi.fish` | after a yes in `moi init`: the screen at login, and the record of what that turned off |
| `/run/moi-backup.lock` | held while a backup runs |
| `/etc/systemd/system/moi.service` | moi's own unit |
| `/opt/services/homepage/` | after a yes in `moi init` where no Homepage ran: moi's own, `compose.yaml` and its `config/` (§ Homepage cards) |
| `/opt/services/uptime-kuma/` | after a yes in `moi init` where no Uptime Kuma ran: moi's own, `compose.yaml` and its `data/` (§ Alerts) |
| `/opt/services/beszel/` | after a yes in `moi init` where no usable hub ran: moi's own hub, `compose.yaml`, its `beszel_data/` and the folder it shares with the server, `beszel_socket/` (§ Beszel) |
| `/etc/systemd/system/moi-metrics-agent.service`, `/usr/local/lib/moi/beszel-agent-<version>/`, the user `moi-metrics`, `<shared folder>/moi/moi-server.sock`, `/etc/moi/beszel-agent-token` | with Beszel on: the agent on the server, its pinned program, its user, its socket and the token it dials the hub with (root, 0600; never in a snapshot) (§ Beszel) |
| `/etc/systemd/system/moi-metrics-relay.socket`, `moi-metrics-relay.service`, `<shared folder>/moi/moi-devbox.sock` | with Beszel on and a devbox: the relay to the devbox's agent (§ Beszel); they go with the devbox |
| `/etc/systemd/system/moi-tunnel.service`, `/etc/moi/tunnel-token`, `/usr/local/lib/moi/cloudflared-<version>/` | with `moi ssh up`: the tunnel connector's unit, the tunnel's secret (root, 0600) and the pinned program (§ Cloudflare); all three go with the tunnel's last name |
| `/etc/systemd/system/moi-app.service`, the user `moi-app`, `/run/moi-app.sock` | with moi's app or the connector: the front door's unit, its user with no root, and the daemon's socket it hands requests to (§ The app) |
| `/etc/systemd/system/moi-terminal.socket`, `moi-terminal.service`, `/var/lib/moi-terminal/keys.json`, `/run/moi-terminal/` | with the whole app: Terminal's units, the public halves of the passkeys that open it, and the passes a passcode gave (§ The app, Terminal) |
| `/etc/ssh/sshd_config.d/00-moi-keys-only.conf` | with `moi ssh up`: sshd takes no passwords (removed by `moi ssh down`) |

## How each area behaves, and why

Each area has a file of its own in [`docs/architecture/`](docs/architecture/): how it behaves, the decisions and their reasons. Read the file of what you change, not all of them, and before changing a decision, read why it was made.

Code comments cite an area by its title, as `ARCHITECTURE.md §` and the name, with a bold lead-in in parentheses after it, and the files cite each other as § and the name; CI's hygiene check fails when a citation names a section or lead-in that is not in this file or in those.

**What moi knows of a server**

| Area | What is in it |
|---|---|
| [Config](docs/architecture/config.md) | The two files moi reads, their keys, how a secret is asked for and kept |
| [Snapshot](docs/architecture/snapshot.md) | What is captured of the server, what is committed and what is ignored |
| [Context](docs/architecture/context.md) | `CONTEXT.md`, the server described for AI assistants, redacted |
| [Audit](docs/architecture/audit.md) | What would be lost or forgotten: coverage, restorability, what survives a reboot |
| [The system](docs/architecture/the-system.md) | Which distribution this is, and the only place that knows |

**What it watches**

| Area | What is in it |
|---|---|
| [Checks](docs/architecture/checks.md) | The checks, their messages (a contract with monitors), healing |
| [Monitors](docs/architecture/monitors.md) | Moi's own monitors in Uptime Kuma, and which are whose |
| [Alerts](docs/architecture/alerts.md) | Installing Kuma, where alerts go, the watchdog, the status page |
| [Beszel](docs/architecture/beszel.md) | Processor, memory and disks over time, the server's and the devbox's |
| [Daemon](docs/architecture/daemon.md) | The one long-running process: its jobs, triggers and boot tasks |

**What it keeps, and how it comes back**

| Area | What is in it |
|---|---|
| [Backup](docs/architecture/backup.md) | What is backed up and what never is, locally and off-site |
| [Bundle](docs/architecture/bundle.md) | Moi's own state in the backup repository |
| [Restore and verify](docs/architecture/restore-and-verify.md) | Rebuilding a server in phases, and proving it afterwards |
| [Rebuilding on another system](docs/architecture/rebuilding-on-another-system.md) | From one distribution to another |
| [Cleanup](docs/architecture/cleanup.md) | What is nobody's any more goes, with an undo |
| [The archive](docs/architecture/the-archive.md) | What is kept before anything is removed or replaced |
| [Updates](docs/architecture/updates.md) | Containers kept up to date: a copy, a new image, a look at whether it is well, and back if not |

**The house and the way in**

| Area | What is in it |
|---|---|
| [Cloudflare](docs/architecture/cloudflare.md) | The one client, token and tunnel, and what stays free |
| [Buckets](docs/architecture/buckets.md) | The two buckets at R2 |
| [SSH](docs/architecture/ssh.md) | `ssh` from anywhere through moi's tunnel |
| [Routes](docs/architecture/routes.md) | A name for each app, at home and in public |
| [Proxy routes](docs/architecture/proxy-routes.md) | Writing a route into Traefik or Nginx Proxy Manager |
| [The shared network](docs/architecture/the-shared-network.md) | The one network the proxy and the apps are on |
| [AdGuard Home](docs/architecture/adguard-home.md) | The client of the house's DNS server |
| [The house](docs/architecture/the-house.md) | DNS, names, the certificate and the router's port |
| [Homepage](docs/architecture/homepage.md) | The client of the page of apps |
| [Homepage cards](docs/architecture/homepage-cards.md) | A card for every name |
| [Firewalls and SELinux](docs/architecture/firewalls-and-selinux.md) | A firewall that runs is used, SELinux stays on |
| [devbox](docs/architecture/devbox.md) | `moi devbox`, on devbox's own library |

**How it talks**

| Area | What is in it |
|---|---|
| [Init](docs/architecture/init.md) | `moi init`: the groups of questions, and where every key comes from |
| [How moi talks](docs/architecture/how-moi-talks.md) | The shape of a question, a step and a change |
| [The app](docs/architecture/the-app.md) | moi on a phone and in a browser: its pages, its look and movements, the demo |
| [The connector](docs/architecture/the-connector.md) | Claude and ChatGPT using moi: grants, tiers, approvals, windows, moi's own pages |
| [The terminal](docs/architecture/the-terminal.md) | Live output, and what never changes when it is piped |
| [The screen](docs/architecture/the-screen.md) | `moi` alone: the server at a glance |
| [An app that was there](docs/architecture/an-app-that-was-there.md) | When an app that runs is used, and what is asked when it does not fit |

**The whole of it**

| Area | What is in it |
|---|---|
| [The whole](docs/architecture/the-whole.md) | What each part of moi has in restore, verify, audit, uninstall, the screen and `doctor` |
| [Security](docs/architecture/security.md) | Secrets, privileges, dependencies and why each |
| [Performance](docs/architecture/performance.md) | The budgets, and how they are measured |
| [Distribution](docs/architecture/distribution.md) | Builds, packages and a release |

## Testing

| Layer | Where | Runs |
|---|---|---|
| Fixture tests | `tests/suite/*.rs` (one test binary) against `tests/fixtures/hosts/{minimal,docker,atlas}` (+ `cases/`) and the four recorded from containers, `{fedora,rocky,arch,opensuse}` (`tests/fixtures/record.sh` records them again), goldens in `tests/fixtures/expected/` | `cargo test`, everywhere |
| Check cases | `tests/check-cases/<check>/<case>/` + `tests/suite/check_cases.rs`: the exact message of `resources`, `storage` and `services` for each machine state | `cargo test` |
| Mutation tests | `tests/suite/fuzz.rs` (parsers survive damaged input), `#[cfg(test)]` in `src/net/http1.rs`; `tests/suite/homepage.rs` (random cards added and removed leave the bytes, damaged files are refused or changed and put back) | `cargo test` |
| Real services | `#[ignore]`d tests in `tests/backup_it.rs`, `tests/monitors_sync.rs`, `tests/share.rs`, `tests/firewall.rs`, `tests/adguard_it.rs`, `tests/proxy_it.rs`, `tests/updates_it.rs`, `tests/alerts_it.rs`, `tests/certificate_it.rs`, `tests/upnp_it.rs`, `tests/beszel_it.rs` …: Uptime Kuma 1.23.17 and 2.5.13 (and moi's own from its compose file), a mail server that keeps what it gets (Mailpit) for their test notifications, Postgres, an S3 server, restic, a network namespace with real iptables, AdGuard Home v1.0.2 from moi's compose file and v0.107.43, Traefik 3 (twice: as it comes, and redirecting all plain HTTP) and Nginx Proxy Manager 2 with a small web server behind them; a DHCP server (dnsmasq) on a bridge of its own; Pebble with pebble-challtestsrv and the pinned release of lego; a small UPnP gateway (`tests/it/igd.py`); Beszel's hubs 0.21.2 and 0.20.0 with its agent 0.21.2 and systemd's socket proxy; `tests/homepage_it.rs`: a Homepage started from the first configuration, one with only its `services.yaml` mounted, one of a user's that gets moi's cards, and PyYAML as the full YAML reader | `standards run integration`; the suite `integration` (services from `tests/it/services.sh`, one test at a time) |
| Budgets | `tests/perf/run.py` against `budgets.toml` (§ Performance) | the suite `budgets` |
| Real machines | `tests/e2e/restore.toml`, a scenario of standards' on two virtual machines: `old-server.sh` builds a server and backs it up, `old-extras.sh` (the firewall's rollback timer firing by itself), `new-server.sh` rebuilds it elsewhere, reboot, `verify-rebuilt.sh`, `ssh-up-test.sh` (the real `cloudflared` release against moi's checksum, `moi-tunnel.service` under real systemd, fake Cloudflare API `fake-cloudflare.py`) | the suite `restore`: Ubuntu on every push to `main`, all systems at night |
| The test server | `tests/e2e/testserver.toml`, `testserver-levels.toml`, `testserver-changes.toml` (with `-names` and `-apps`) and `testserver-crash.toml`, each one virtual machine with everything of moi on it, where a chat signs in at the connector and tries every command with every grant, makes and undoes every change, is answered by a phone in software, and goes on after moi was killed, the disk was full, Docker, Cloudflare or the network was away and the machine was rebooted (§ The connector, The test server) | the suites `testserver`, `testserver-changes` and `testserver-crash`: Ubuntu on every push to `main`, Fedora too at night |
| Real SSH client | `tests/e2e/ssh-client-test.sh`: the command `moi ssh connect` prints, run by another user with Cloudflare's released `cloudflared` and OpenSSH through `ws-bridge.py` to a real sshd; `tests/ssh_it.rs` runs moi's probe against the same origin | the suite `ssh-client`, at night |
| Real systems | `tests/e2e/systems-test.sh`: moi in a container of Debian 13, Ubuntu 24.04 and 26.04, Fedora, Rocky Linux 10, Arch Linux and openSUSE Leap: every package of the names table is installed with the commands moi shows, the chosen and held packages are compared with the package manager's own list, a snapshot must change nothing in `/etc`, `/usr` or `/var` outside moi's state, and no file the audit calls custom may be a package's | the suite `systems`: Debian 13 on every push to `main`, all of them at night |
| Packages | `tests/e2e/install-test.sh` (installer against locally served release files), `package-test.sh` (deb/rpm on Ubuntu, Debian, Fedora, Rocky Linux) | the suite `packages`, on every push to `main`, at night and for a release |

**One test binary.** The fixture tests are modules of one binary, `tests/suite/main.rs`, which also loads `tests/common` and `tests/fakes` once. Each file of `tests/` was a binary of its own, and each linked the whole of moi and its dependencies again: a test build was 13 GB of `target/` with 73 binaries of 160 MB (3.3 GB of binaries without debug info, which CI leaves out), and as one it is 1.8 GB, 0.6 GB of binaries, in half the time (2m05s against 4m07s, measured on two cores). The files with the `#[ignore]`d tests against real services (`tests/*_it.rs`, `monitors_sync.rs`, `share.rs`, `firewall.rs`) stay binaries of their own, and run one at a time (`--test-threads=1` in `tests/ci.toml`): they share the services. A file in `tests/suite/` runs only if `main.rs` declares it (`mod name;`); CI's `sync` check fails on one that is not declared. Since they run side by side, a test's scratch directory (`common::scratch`) carries a hash of the test's name. One test alone: `cargo test --test suite -- --exact <module>::<test>`.

`FixtureHost` (`src/host/fixture.rs`, documented in `tests/fixtures/README.md`): files from the fixture's `root/` (read-only; a test adds an overlay to write), canned command outputs keyed by command line, a fake Docker engine, a scripted network (`net` file or a handler), a fixed clock that moves only when told (`advance`) or when something "waits", a terminal that answers what the test queued. A *case* layers differences over a fixture server. `MOI_ROOT=<fixture dir>` makes the binary itself use it (read-only unless `MOI_ROOT_OVERLAY=<dir>`); a `MOI_ROOT` that is not a fixture is an error, never a fallback to the real system. `atlas` is an invented server (the one of `examples/homelab.toml`) and the reference for goldens; keep new situations out of it when they would disturb its goldens (use a case).

**Nothing in the repository is a real person's or server's.** `atlas` is the server of `examples/homelab.toml`: its user (`alex`), its own apps, which a deploying tool runs (`shelfmark`, `stencil`, `compass-ui`), its addresses, disks and ids are invented, in the shape of real ones (a serial is a serial, an address stays in a private range), so that the parsers read what they would read on a server. Apps anybody can run (Jellyfin, Outline, Supabase, the known apps of `src/apps.rs`) keep their names, because they are what the tests are about. A new fixture, case, test, example or comment does the same, and a comment says what is true of the thing it is about, never where or when that was learnt. What stays is where moi comes from: its crate (`cestmoi` on crates.io), its repositories and the address of its installer. *Held by:* CI's hygiene check fails when a file or a path in the tree holds a word of the list in the CI secret `PERSONAL_DENYLIST`; the list is never written into the repository, not even into a test, and the check says the file and line, never the word. A run without the secret (a pull request from a fork, a contributor's machine) checks everything else.

Reading a CI failure: `standards wait` after a push, or `standards why <run>`: each failure with its place, what it said and how to run it alone. The VM runs print every command (`set -x`); their log is in the run's artifacts.


## CI

CI is the shared pipeline ([prabhask5/standards](https://github.com/prabhask5/standards)). It finds by itself what every Rust repository has: the tests (nextest), rustfmt, clippy with warnings as errors, the oldest Rust that `Cargo.toml` promises, unused dependencies, licenses and advisories, secrets, links and the sections this file is cited by, and the hygiene of the tree, with moi's own words in `[hygiene]` of `tests/ci.toml`. That file also names the suites it cannot see:

- `integration` and `budgets` on every pull request, beside what is found.
- `restore`, `whole`, the six of `testserver`, `systems` and `packages` on every push to `main` with their first system, and at night and for a release with all of them; `ssh-client` at night. *Not on pull requests:* a virtual machine takes 20 to 35 minutes, and every pull request that touched `src/` waited for the slowest. What such a run finds on `main` opens an issue.

They run the static x86_64 binary a release would have (`needs = ["release"]`). The machines, their firewall and SELinux, the reboots, the way out they test with and the mirrors they download through are standards'; what is in `tests/e2e` is only what is asked of moi. `standards run restore --on ci --system fedora` runs one from a checkout.

`ci / required` gates merges into `main`, which takes squash-merged pull requests only. **A red night opens an issue**, and the next green one closes it. Releases are described in [§ Distribution](docs/architecture/distribution.md).

## Limits

What no test in the repository stands in for, and the gaps left on purpose.

- **Real third-party accounts.** `moi ssh up` is tested against a fake Cloudflare API and the real `cloudflared` under real systemd; nothing has run against a live Cloudflare account (§ Cloudflare, Tested, lists what that leaves open; `scripts/try-cloudflare.sh` is the list of commands for trying it). The API shapes were checked against Cloudflare's documentation and cloudflared's source in December 2026. The off-site repository is tested against a local restic repository and an S3 stand-in, not R2 itself.
- **A real hang of a network card.** The rule is tested with the kernel lines of a real hang and a fake `ethtool`; that `ethtool -r` ends a real one has not been seen, because a hang cannot be made to order.
- **`moi devbox up` on real Incus** with the devbox gateway as a service of the server's own, its `INPUT` rules and the "Devbox Updates" monitor is covered by devbox's fakes and moi's goldens, not by a VM test.
- **Homepage's disks on real drives.** The first configuration's cards, status dots and proxy run against a real Homepage in the integration stage; the disks on top were seen once with directories of a real filesystem mounted in, not with separate drives, and not at all in CI. A drive that is mounted after the container started is not seen until Homepage restarts.
- **Publishing.** crates.io publishing waits for its repository secret (CLAUDE.md, Releases). A release needs the devbox-core version it was built against on crates.io (§ devbox (Versions)).
- **Proxy routes on a real server.** The module is tried against a real Traefik 3 and a real Nginx Proxy Manager in containers, with a fixture server in between (its files are the directory Traefik watches, its Docker engine repeats what the real one says); no test writes into a deploying tool's Traefik on a server. Traefik refusing moi's own file is played from a log line of the real one, because moi writes no file a real Traefik refuses. HTTPS routes in Nginx Proxy Manager are covered by the played API only (§ Proxy routes).
- **Public names at Cloudflare.** `moi route` ran against the fake API, a played Traefik and (for `put_over`) the real proxies; `matchSNItoHost` was seen once through a quick tunnel. No name was made in a real account (§ Routes, Not verified). The wildcard record was made only at the fake, which has no resolver: that the exact record wins over `*.<domain>` is DNS's rule, not something a test here saw.
- **AdGuard Home's DHCP** is switched on only against a fake: no test hands out addresses on a real network. That AdGuard Home's question finds a real second DHCP server is tested against dnsmasq on a bridge in the integration stage, not on a home network.
- **The house without a real router, TV or Let's Encrypt**: UPnP runs against fake gateways, type 65 is asked by the test's own client, and certificates come from Pebble (§ The house, Not verified).
- **Beszel on a real server.** The hub, the agent and the relay ran against the real hubs and agent in containers (§ Beszel, Tested), with a fixture server in between; moi's two units have not run under a real systemd, and the agent's container stands in for the unit's program, with the unit's environment.
- **Left out deliberately:** Kuma users with two-factor authentication are refused (use a user of moi's own without it); heal rules have no interval trigger; one off-site repository.
