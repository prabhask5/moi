# moi

**One binary that runs your Linux server.** moi watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs your health checks, keeps Uptime Kuma in sync, backs up what matters off-site, and rebuilds the entire server on new hardware with one command — then proves the rebuild survives a reboot.

It replaces the cron jobs, shell scripts and one-off systemd units a self-hosted server accumulates.

> **Status: before 1.0.** Released on GitHub (static binaries for x86_64 and aarch64, `.deb`, `.rpm`; `install.sh` takes the latest). Every command is implemented and tested in CI against fixture servers, real services and real virtual machines (backup → rebuild on a second machine → reboot → verify).

## What it does

- **Pick up** — `moi snapshot` captures Docker (compose, swarm, networks, volumes), systemd, cron, firewall, packages, users, disks and directory layouts, scripts, Incus, and your monitoring setup into a git history. The daemon re-captures within minutes of any change.
- **Context for AI** — `CONTEXT.md` describes the server as it is (secrets redacted) with rules for making safe, reproducible changes; Claude Code on the server reads it automatically.
- **Audit** — what isn't backed up, what a rebuild wouldn't restore, what wouldn't survive a reboot, what data sits on the wrong disk.
- **Health checks** — resources, storage (incl. SMART: counters that rise against each disk's baseline, scheduled self-tests, sleeping disks left asleep), containers/swarm services, HTTP and database checks, edge/public probes, firewall rules, self-healing actions; results pushed to Uptime Kuma.
- **Uptime Kuma sync** — uses the monitors that already have the names it wants (same push tokens, same history), creates what is missing, and keeps its own as configured.
- **Backups** — dumps every database, backs up configs and app state (never fungible data like media libraries) locally and off-site with restic, with a Cloudflare R2 free-tier guard.
- **Put down** — `moi pull` + `moi restore` rebuild the server on new hardware phase by phase, databases first, then `moi verify` after a guided reboot.

## Install

```bash
curl -fsSL https://get.prabhas.io/moi/install.sh | sh
sudo moi init
```

The installer downloads the static binary for your CPU from the release, checks it against the release's `SHA256SUMS`, and installs nothing if they disagree. `sh -s -- --version X.Y.Z` installs a particular version.

Or with Cargo (Rust 1.89 or newer; the crate is `cestmoi`, the binary `moi`):

```bash
cargo install cestmoi
sudo install -m 755 ~/.cargo/bin/moi /usr/local/bin/moi   # where the service can start it
sudo moi init
```

`moi completions bash|zsh|fish` prints a completion script.

## Commands

| | |
|---|---|
| `moi init` | discover the server, write `/etc/moi/moi.toml`, install the service |
| `moi snapshot` · `moi log` · `moi diff` | capture state, history |
| `moi context` · `moi notes` · `moi audit` | AI context, your notes, gaps |
| `moi check [name]` · `moi check storage --ack [disk]` | run health checks; accept a disk's current SMART counters and failed self-test as its new baseline |
| `moi monitors sync [--dry-run] [--prune-orphans]` | Uptime Kuma: bind the monitors that exist by name, create the missing ones, keep moi's own right (name, interval, tag; never the token or the history); name the monitors whose target is gone and, with `--prune-orphans`, delete them after asking (a copy of each is kept) |
| `moi backup [--dry-run]` · `moi push` · `moi pull` | backups and the state bundle |
| `moi restore` · `moi verify` | rebuild and prove it |
| `moi migrate plan\|shadow\|compare\|switch\|rollback\|finish` | move off legacy scripts without breaking monitors |
| `moi devbox up\|down\|update\|status\|doctor\|password` | set up and run a [devbox](https://github.com/prabhask5/devbox) VM (sleeps when idle, VS Code in the browser, `ssh devbox` with plain OpenSSH, the Rex app on the phone): everything devbox's own host commands do, with moi's firewall, monitors, records and rebuild. `up` installs devbox's release when the server has none (`--release`, `--no-install`), finds Traefik's network, snapshots an existing VM before changing it (`--no-snapshot`, `--keep-snapshot-schedule`) and asks for a GitHub token (not shown as you type) when it finds none; `update` installs devbox's newest release and goes back if it fails. With a Cloudflare API token (`cloudflare_api_token`, Zone → DNS → Edit) the DNS step is moi's too: `up` makes the SSH host's DNS-only record, the daemon keeps it on your public address, `down` takes it away (`[devbox] dns = "off"` leaves it to your DDNS; an address record already on that name is shown in the plan and becomes moi's) |
| `moi devbox ssh keys [add\|pair\|remove]` · `moi devbox ssh connect` · `moi devbox ssh status` | SSH to the **devbox VM**: the keys let in (list, add one — `add -` reads it from standard input —, pair the phone by a QR code, take one away), the one block to paste on each computer (then `ssh devbox`), and how its SSH stands |
| `moi devbox ntfy show\|test\|rotate` | where devbox's pushes to your phone go: how to subscribe, a test push, a new topic |
| `moi ssh up\|status\|connect\|authorize\|confirm\|down` | SSH to **the server itself**: `ssh <server>` from anywhere through a Cloudflare Tunnel of its own, run as a host service: one command on the server (`moi ssh up`, which needs a Cloudflare API token and asks for it), one on each computer (`moi ssh connect` prints it; the computer needs Cloudflare's `cloudflared`). The tunnel carries SSH and nothing else, so the way in does not depend on Docker or on a tunnel your sites use; a name that pointed elsewhere is shown in the plan before it is pointed at it. `up` also turns sshd's password logins off once a key may log in as you (`[ssh] keys_only = false` keeps them). Where Cloudflare Access is in front of the name, `up` also turns on a terminal in the browser at `https://<hostname>/` with short-lived certificates, for a phone (`[ssh] browser = false` leaves it out). `down` removes everything `up` made |
| `moi status` · `moi firewall apply\|diff\|status` · `moi uninstall` | the daemon's jobs; the managed firewall chains; remove moi |
| `moi completions bash\|zsh\|fish` | shell completion script |
| `moi config check` · `moi config path` | validate `moi.toml` + `secrets.toml`, print the effective config with secrets masked |
| `moi secret set\|list\|unset <name>` | put a secret into `secrets.toml` (typed without echo, `--stdin` or `--from-file`), list which settings use which secret and which are missing, remove one |

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`, default `secrets.toml` next to the config), `--json`, `--quiet`.

On a terminal, moi shows what it is doing as it does it: a spinner, a progress bar and the time left for long work, a line on why it takes time, and colour. Piped or redirected it prints plain text; `NO_COLOR=1` turns colour off, `--quiet` the live part, and `MOI_PLAIN=1` both.

Every command needs root except `completions` and `config path`. Typed without `sudo`, moi starts itself again through `sudo` with the same arguments, so sudo asks for your password and the command runs as if you had typed `sudo moi …`. `MOI_CONFIG`, `MOI_SECRETS` and `MOI_SECRET_*` go along; `MOI_NO_SUDO=1` turns this off.

Exit codes: `0` ok · `1` problems found · `2` error.

## Quickstart

```bash
sudo moi init              # looks at the server, writes /etc/moi/moi.toml, starts moi.service, takes the first snapshot
sudo moi audit             # what is not backed up, would not survive a reboot, would not be restored
sudo moi context           # /var/lib/moi/state/CONTEXT.md: the whole server in one file for an AI assistant
sudo moi check             # the health checks, once, by hand
sudo moi status            # what the daemon runs and when
```

`moi init` never overwrites a configuration that exists and switches nothing on that changes the server: backups are a commented proposal in the file it writes, monitors and the firewall are sections you add. Everything moi does before that is reading. `moi init --dry-run` prints the file it would write and writes nothing; `moi init --fresh` moves an earlier moi install aside (to `/var/lib/moi/archive/pre-fresh-<time>/`, its migration rolled back first) and starts again.

To rebuild a server elsewhere: `moi pull --repository <URL>` on the new machine, `moi restore --bundle <DIR> --dry-run` to see every step, then without `--dry-run`. It asks before each phase, formats a disk only after you type `FORMAT` and its name, and ends with `moi verify` and the reboot that proves the result.

## Moving from your own scripts

If cron jobs and scripts already check the server, push to Uptime Kuma and run the backup, `moi init` adopts them: the configuration it writes does what they do today — the same monitors, limits, checks, heal units, boot order, firewall rules, backup schedule and repository — with a comment on each value naming the script, unit or timer it came from. Secrets are taken from the scripts and their env files. What it cannot settle is listed under `decide:` at the end and at the top of the file; that list is your whole review. Nothing changes on the server until the migration below switches a piece over, and init offers to start its shadow (`--yes` starts it).

moi then takes over one piece at a time, on the same monitors with the same tokens:

```bash
sudo moi migrate plan       # what would replace what; changes nothing
sudo moi migrate shadow     # moi runs alongside and only watches; missing secrets are taken from your scripts
sudo moi migrate compare    # after an hour: do moi's messages match what your scripts told Kuma?
sudo moi migrate switch     # per item: your cron file or unit is stopped, moi reports in its place
sudo moi migrate rollback   # puts back what switch stopped
sudo moi migrate finish     # a week later: removes the old files (copies stay in /var/lib/moi/archive)
```

A check is switched only when its last twelve messages matched (`--force` overrides). Nothing is deleted before `finish`, and `finish` refuses until moi's own backup has succeeded.

## Configuration

One file, `/etc/moi/moi.toml`; an empty file is valid and gives snapshots, context and audits only. A feature is switched on by adding its section. Secrets never go in it: write `"secret:NAME"` and put the value under `[secrets]` in `/etc/moi/secrets.toml` (mode 0600) or in the environment as `MOI_SECRET_NAME`.

```bash
moi config check          # every problem at once, as file:line:col; then the effective config, secrets masked
moi config check --json   # the same for scripts
sudo moi secret set kuma_password                         # change one: typed without echo, mode 0600, comments in the file kept
sudo moi secret set cloudflare_api_token --from-file token # for scripts; or --stdin
sudo moi secret list      # each secret and the settings that use it, or `unused`; references with no value are `missing` (exit 1)
```

You never have to enter a secret beforehand: run in a terminal, each command asks for the ones it needs and does not have (without echo), tries those it can try, and stores them the same way. `moi devbox up` and `moi ssh up` ask for the Cloudflare API token and say which permissions it needs, `moi monitors sync` for the Kuma login, and the first `moi context share` for its bucket and keys (it writes `[context.share]` itself). Setting the Kuma login tries it and says `Kuma login ok` or why not.

Every key with its default and what it does is in [examples/moi.toml](examples/moi.toml); a [minimal](examples/minimal.toml) file and [a real homelab](examples/cestmoi.toml) show how the sections go together.

## Questions

**Does it need Docker, or Uptime Kuma, or restic?** No. Each is used when it is there: without Docker there is nothing of Docker to record, without a `[monitors.kuma]` section nothing is pushed, and restic is needed only for off-site backups.

**What does it change on my server?** Until you add sections to `moi.toml`: its own files (`/etc/moi`, `/var/lib/moi`, `moi.service`). Backups, monitors, heal rules, boot tasks and the firewall act only when configured; anything destructive asks first and keeps what it replaces.

**Where are my secrets?** In `/etc/moi/secrets.toml` (root only), never in `moi.toml`, the journal, `CONTEXT.md` or `--json` output — values are masked wherever text leaves the process. The state directory does hold copies of your configuration files as they are; it is root-only, and the off-site bundle is encrypted by restic.

**What is backed up?** What makes the server *that* server: configuration, databases (as dumps), application data, moi's own state. What you declare replaceable under `[data] fungible` — media, downloads, rebuildable VMs — is never backed up and never reported as a gap. `moi backup --dry-run` shows the list.

**How do I remove it?** `sudo moi uninstall` stops the service and removes what moi wrote outside its own directories; `--purge` also deletes the state. Monitors in Kuma, firewall rules in the kernel and backups in their repository are left as they are.

**Do I have to list my public sites?** Not with Traefik: `public_urls = "traefik"` under `[checks.edge]` makes the edge check read Traefik's routers (its file provider and Docker labels) on every run and probe each public host. An app scaled to zero, or whose containers are stopped, is skipped and named as paused, and checked again once it runs. `paths` sets the path probed on a host whose `/` does not answer 2xx/3xx, `exclude` leaves hosts out, and `also` adds sites served outside Traefik.

**Which systems?** Linux with systemd, x86_64 and aarch64. The binary is static.

## Development

```bash
cargo test                                                           # unit and integration tests, on fixture servers only
scripts/ci.sh                                                        # everything CI runs: fmt, clippy, tests, budgets
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check       # run moi against a fixture server instead of this machine
```

Rust stable (1.89 or newer). Tests never touch the machine they run on: every access to the system goes through one trait, and the tests give it a fixture server from `tests/fixtures/hosts/`. [docs/development.md](docs/development.md) has setup and every command; [ARCHITECTURE.md](ARCHITECTURE.md) explains how each area works and why; [CLAUDE.md](CLAUDE.md) holds the rules and how releases are made.

## License

[MIT](LICENSE) © 2026 Claude Code
