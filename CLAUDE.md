# moi

For whoever works on moi, human or AI. `README.md` is for the people who use moi; this file is what moi is, its commands, the rules, and how it is developed and released. [`ARCHITECTURE.md`](ARCHITECTURE.md) is how moi works and why: the module map, every area in depth with its decisions, the test layers and its limits; [`docs/development.md`](docs/development.md) is setup and every command. When the code and this file disagree, fix one of them in the same change.

## 1. What it is

**moi** is a single Rust binary that runs a Linux server's infrastructure: it watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs the health checks, keeps Uptime Kuma in sync, backs up what matters off-site, and rebuilds the whole server on new hardware with one command, proving afterwards that the rebuild survives a reboot.

It replaces the pile of cron jobs, shell scripts and one-off systemd units that self-hosted servers accumulate. The reference server of the tests is an invented homelab, **atlas** (the fixture `tests/fixtures/hosts/atlas/`, the server of `examples/homelab.toml`); every feature must work on *any* Linux server with systemd, configured only through `moi.toml`.

Crate: `cestmoi` (crates.io). Binary: `moi`. License: MIT. Rust stable, edition 2024.

Product pillars, used to break ties:

1. **Never lose identity, never back up the fungible.** Configs, databases and app state are the server's identity and are backed up and restorable. Media libraries, downloads, rebuildable VMs, images and caches are fungible: never backed up, never reported as gaps once declared.
2. **Add and remove, never migrate.** moi makes its own thing, then removes the old one: no code detects, converts or takes over an older setup. What moi made, it keeps in sync and cleans up without asking. What moi did not make is removed only after a question, which `--yes` never answers; without a terminal nothing of this kind is removed. An app that already runs is used where it is: using it means adding entries, not converting what it holds.
3. **Fast and quiet.** One long-running daemon, no process-per-check. Reads the kernel and the Docker API directly. A full check cycle costs milliseconds; idle cost is near zero. Budgets are enforced in CI (ARCHITECTURE.md § Performance).
4. **Safe by default.** Read-only unless told otherwise. Destructive actions (formatting a disk, applying a firewall over SSH, overwriting files, deleting anything) need an explicit confirmation, keep a backup of what they replace, and can be rolled back.
5. **Truthful output.** Health messages are precise and stable (other tools and humans parse them); the context file states only what was observed, with secrets redacted.

## 2. Commands

| Command | What it does |
|---|---|
| `moi` | The screen: how the server is, at a glance, for the width of the terminal. Needs no root; the same at login after a yes in `moi init` |
| `moi init [--dry-run] [--yes] [--network NAME] [--backup-dir DIR] [--weekly-clean] [--login-screen] [--ending W] [--domain D] [--no-kuma] [--kuma-user U] [--alerts email\|phone\|both\|none] [--notification N] [--email-… / --smtp-… / --ntfy-…] [--default-notifications] [--watchdog-url-file F \| --no-watchdog] [--status-page \| --no-status-page] [--status-title T] [--status-description T] [--status-footer T] [--status-name N] [--no-adguard] [--adguard-user U] [--adguard-password-file F] [--adguard-devices router\|dhcp\|none] [--free-port-53]` | Discover the server, write `/etc/moi/moi.toml` + `secrets.toml` (and the firewall rules files, from the live chains), then ask in groups for what the machine does not show (the shared Docker network, backups, Uptime Kuma (installed where none runs), where alerts go (email, phone, both or not now, each tested at once), the watchdog and the status page, AdGuard Home (installed where none runs, or the one that runs used where it is; the two names for the house, and how its devices come to use it), what names on the home network end in and whether there is a public domain), install `moi.service`, take the first snapshot, ask whether moi's screen replaces the system's text at login, and end with the cleanup. Run again it shows what is set, asks what is missing and changes a group only when the owner names it; an existing configuration is never overwritten; `--dry-run` prints the configuration and writes nothing; `--yes` asks nothing, takes the defaults and the flags, removes nothing moi did not make and says what it left open |
| `moi snapshot` / `moi log` / `moi diff [rev]` | Capture full server state into the versioned state dir; show history |
| `moi context` / `moi notes` | Regenerate `CONTEXT.md`; edit the owner's notes merged into it |
| `moi context share [--ttl 1h]` | Expiring link to CONTEXT.md (private R2 bucket, presigned) for pasting into AI chats; the first one asks for the bucket and its keys, tries them and writes `[context.share]` |
| `moi audit` | Gaps: not backed up, not restorable, lost on reboot, data on the wrong disk; what a cleanup would offer |
| `moi clean` | What is left over and nobody's, with its size, what starts it and when it last ran; at a terminal, after a full backup, removes what the owner says (data only after its group's name is typed), everything but data into an archive first; without a terminal it only lists |
| `moi check [name] [--push]` / `moi check storage --ack [disk]` | Run health checks (built-in + custom) and print/push results; `--ack` makes the disks' current SMART counters (and a failed self-test) their new baseline |
| `moi monitors sync [--dry-run]` / `moi monitors list` / `moi monitors manual <name>` / `moi monitors managed <name>` / `moi monitors test` | Make moi's Uptime Kuma monitors (tag `moi` and an owner key in the description) for checks, containers and backups, put them right in place, pause and delete those whose target is gone, and ask about a monitor of another's that is in the way (replace it with a copy in the archive, or keep it: tag `manual`); list every monitor and whose it is; hand one of moi's over to the owner, or give it back; `test` sends a test through every place moi's alerts go (exit 1 when one could not be sent) |
| `moi backup [--dry-run]` | Database dumps + identity data → local archive → restic off-site (+ state bundle) |
| `moi push` / `moi pull` | Upload/download the encrypted state bundle |
| `moi restore` / `moi verify` | Phased rebuild on new hardware; post-reboot verification |
| `moi recovery-card` | What must be kept outside the server to rebuild it |
| `moi daemon` | The service: scheduler, watcher, checks, heal actions, boot tasks, backups |
| `moi status` | What the daemon runs and when (asked over `/run/moi.sock`); one line for each part in use that does not work on this system, and for each thing devbox's gateway says is wrong |
| `moi doctor` | What this system is (distribution, family, tested or not) and, for each part of moi, `works`, `off`, `missing` or `not here`; at a terminal offers to install what is missing for the parts in use, showing the exact commands first; needs no configuration; exit 1 when a part in use does not work |
| `moi firewall {apply,diff,status}` / `moi firewall open <port>[/tcp\|/udp] [--from <network>]` / `moi firewall close …` | The managed firewall chains: apply atomically (rolled back over SSH unless confirmed), compare, report; with firewalld or ufw running, that firewall is in charge: `status` says so and what moi opened in it, `apply` and `diff` refuse and name it. `open` and `close` let a port in, and stop, in whichever firewall is in charge; nothing closes a port moi did not open |
| `moi completions {bash,zsh,fish}` | Shell completion script |
| `moi config check` | Validate config + secrets, print the effective config |
| `moi secret {set,list,unset}` | Put a secret into `secrets.toml` (no echo, `--stdin`, `--from-file`) keeping its comments; list keys with the settings that use them, `unused` and `missing` (exit 1); remove one |
| `moi devbox {up [--release T] [--no-install] [--metrics-key K \| --no-metrics] [--ssh-port P] [--http-port P] [--router-port \| --no-router-port],down,update,status,doctor,password}` | Set up, update and run a [devbox](https://github.com/prabhask5/devbox) VM through devbox's library, with moi's firewall, monitors and records, the editor's public name as a route of moi's (and `code.<ending>` leading to it at home), (with a Cloudflare token) the SSH host's DNS record, and where the router offers UPnP the router's port after a yes, kept by the daemon |
| `moi devbox ssh keys [add <file\|key line\|-> [--name N] \| pair [--name N] \| remove <name\|fingerprint>]` / `moi devbox ssh connect [--name N] [--port P]` / `moi devbox ssh status` | SSH to the devbox VM (not the server): the keys the gateway's SSH server lets in (`-` reads one from stdin; `pair` lets the phone in through a one-time link), the block a computer pastes, and how it stands |
| `moi devbox ntfy {show,test,rotate}` | Where devbox's pushes to the owner's phone go: how to subscribe, a test push, a new topic |
| `moi ssh {up,status,connect,authorize,confirm,down}` | SSH to the server itself from anywhere: moi's own Cloudflare Tunnel with its connector as the host service `moi-tunnel.service`, an Access application in front of the name (only the owner, one-time PIN), then the rule and the DNS record, sshd on keys only, the `ssh` check; prints the one command for a computer (an SSH `Host` block whose `ProxyCommand` is Cloudflare's `cloudflared access ssh`); `down` removes what moi made and puts nothing back |
| `moi route list [--all]` / `moi route add [container] [--name N] [--port P] [--who me\|anyone] [--email A] [--health PATH] [--public PATHS] [--block PATHS] [--only PATHS] [--keyword W] [--video public\|home] [--at-home direct\|cloudflare] [--domain D] [--yes]` / `moi route edit <name> […the same] [--on\|--off]` / `moi route remove <name>` / `moi route test <name>` | The names of the apps: one on the LAN for every container with a web page, kept by the daemon (`<name>.<ending>`; switched off, renamed or given a port by `edit`), and public names made after a yes: the sign-in at Cloudflare Access first, the route in the proxy last, and a monitor; `list` shows every name, every path open to everybody and why a container has no name; `remove` takes a public name away at once; `test` follows a name from outside to its container and says where it stops (exit 1) |
| `moi certificate [status\|renew]` | The certificate from Let's Encrypt for the public names answered at home (the editor's, an app's that serves video): the names, until when, why the last try failed; `renew` asks now. Made and renewed by the daemon |
| `moi cloudflare status` | Everything moi has at Cloudflare (tunnel, connector, rules, records, Access applications, policy), what is wrong and what the API token lacks; the daemon looks once a day and puts moi's own right |
| `moi cloudflare r2 [--backup] [--context] [--backup-bucket N] [--context-bucket N] [--keys-from FILE] [--yes]` | Make moi's own R2 buckets with the one token (`moi-<server>-backup`, `moi-<server>-context`), guide the owner through their S3 keys once and try them, then write `[backup.offsite]` and `[context.share]`; a bucket moi did not make is never taken over, and the one a server backed up to before is kept until a whole backup is in moi's own and its name is typed |
| `moi uninstall` | Remove moi and nothing more: the service, the context copies; then ask whether the history and archive in the state directory go too (the server's name is typed; without a terminal they are kept) |

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`), `--json`, `--quiet`. A command that needs root (all but `moi` alone, `completions`, `config path` and `man`), run by another user, starts itself again through `sudo` (`src/elevate.rs`; `MOI_NO_SUDO=1` turns it off). Exit codes: `0` ok, `1` the command worked and found problems (check, audit, verify), `2` usage, configuration or runtime error. The clap definitions in `src/cli.rs` are the authority; `tests/cli.rs` holds every command to this table.

## 3. Architecture

The module map, the files moi keeps on a server, and how each area behaves and why are in [ARCHITECTURE.md](ARCHITECTURE.md). The rules the architecture rests on:

- **Every OS interaction goes through `host::Host`** so every feature is testable against fixtures in `tests/fixtures/`. A test never reads the real `/proc`, `/etc` or Docker socket.
- No async runtime. The daemon is a loop sleeping on a channel with one thread per running job; outbound HTTP (`net`) is blocking, and so is Kuma's socket.io client, which uses the long-polling transport on top of it. The Docker API client is blocking (local socket, one short request per connection; the daemon follows the event stream on its own thread). Collectors may use rayon or tokio tasks; pick one per module and say why in a comment.
- External tools moi shells out to on purpose: `restic` (backups), `smartctl`, `journalctl -k` (kernel log for checks and the `network_hang` trigger), `ethtool -r` (heal: resetting a network card that hangs), `iptables` / `iptables-save/restore` (and `ip6tables…`) / `nft`, `firewall-cmd` and `ufw` (the firewall that is in charge, where one runs: asked, and a port let in or taken out again), `restorecon`, `chcon` and `semanage fcontext` (SELinux: the label of its place for what moi wrote, and `container_file_t` for a directory moi made for a container), `curl` (a repository file the names table names, before installing from it), `systemd-run` (the firewall's and `moi ssh`'s rollback timers), `cloudflared` (downloaded in a pinned version, run only by `moi-tunnel.service`), `lego` (downloaded in a pinned version: the certificate for the names at home, its proof made by moi), `uname -m` (which build of them), `useradd`/`userdel`/`passwd -l` (the second name the terminal in a browser signs in as), the system's package manager through `system::packages` (`apt-get`, `dnf`, `pacman -S`, `zypper`: installing what a part needs after a yes, and in `moi restore`; reading goes through their files, with `rpm -qa` only where the RPM database is not SQLite), `sshd -T` and `sshd -t` (read-only), `pg_dumpall`/`mysqldump` (inside containers via Docker exec), `docker compose up -d` (heal and boot: Compose has no API), `systemctl show` / `systemctl disable --now` and `journalctl -t CRON` / `--vacuum-size` (the cleanup: what starts a unit and when it last ran; removing what the owner said), the package managers' own list of packages nothing needs (through `system::packages`), `docker run --rm --network … nc -z` (`moi verify`'s `boot.reach` probes: a throwaway container on the network is the only honest test that it reaches a service), `incus`; and for snapshots the read-only system tools `systemctl`, `ip`, `ss`, `resolvectl`, `lsblk`, `blkid`, LVM/mdadm/zfs/btrfs, `ufw`/`fail2ban-client`/`cscli`, `tailscale`, `wg`. Each is optional and feature-detected (`snapshot::run_tool`): absent means "nothing to record", never an error.
- Errors: `thiserror` in the library, `anyhow`-style context only at the CLI edge. User-facing errors say what to do next.
- No `unsafe` without a comment proving it is needed. `#![forbid(unsafe_code)]` unless a module opts out explicitly.
- Output that other systems consume (Kuma messages, `--json`) is covered by golden tests; changing it is a breaking change.

## 4. Development

```bash
cargo run -- --help
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check        # the binary against a fixture server
MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot   # … with somewhere to write
MOI_UPDATE_GOLDEN=1 cargo test --test <file> <test> -- --exact         # rewrite the golden files that test compares with; review the diff
```

Toolchain: Rust stable, MSRV in `Cargo.toml` (`rust-version`, built in CI). Formatting `rustfmt` (`rustfmt.toml`), lints `clippy -D warnings` with the lint set in `Cargo.toml`, dependency policy `cargo deny` (`deny.toml`: permissive licenses only, no git dependencies). macOS is fine for development: nothing in the tests needs Linux, because nothing in them touches the machine.

### Hard rules

- **Never run moi, tests or scripts against the real system of the machine you are on** (no real `/etc`, `/proc`, Docker socket, `systemctl`, `iptables`). Tests use `FixtureHost`; what needs a real machine runs in CI containers and VMs.
- **Only `src/system*` knows the distribution** (ARCHITECTURE.md § The system). No other file looks for `apt-get`, `rpm` or `/var/lib/dpkg`, names a package, or runs a package manager: it asks `system::detect`, the names table (`system/names.rs`) and the parts table (`system/parts.rs`). A file whose ownership is unknown or in doubt counts as the system's. Never `pacman -Sy <package>`; never a package manager's command in a snapshot.
- **Every OS interaction goes through `host::Host`** (§ 3). A new kind of access is a new trait method with a `RealHost` and a `FixtureHost` implementation, never a direct call.
- **Never weaken a check case** to make it pass: the messages of `resources`, `storage` and `services` are a contract with monitors and people (ARCHITECTURE.md § Checks; `tests/check-cases/`). An `expected` file changes only with a change of the message that the pull request names as breaking.
- **No command looks hung, and plain output never changes.** Long work shows on a terminal through `crate::ui`, which is devbox's module `devbox_core::ui` (ARCHITECTURE.md § The terminal): a spinner, a bar and the time left, the latest mid-message, a plain-words reason. It draws on stderr only when that is a terminal and colours stdout only when that is one, so piped output and `--json` stay byte for byte what the golden tests hold. Tests call `cli::execute`, which never draws. A change to how the terminal looks is a change in devbox, released as its crates, then taken up here.
- **`moi devbox` runs devbox's own commands** (`devbox_core::commands`, through `devbox::run`): their questions, steps and text are devbox's. What moi adds lives in `src/devbox.rs` as moi's part (`UpExtras`: the DNS record, the "Devbox Updates" monitor; the firewall manager; the records afterwards). Never copy a flow from devbox into moi; if moi needs it to differ, the change goes into devbox's `Front`/`UpExtras` first (ARCHITECTURE.md § devbox).
- **Output that other systems read is a contract**: Kuma messages, `--json`, CONTEXT.md's structure, `moi ssh connect`'s command. Golden files pin them; changing one is a breaking change and is said so in the PR.
- **A command asks for the secrets it needs, at the moment it needs them** (ARCHITECTURE.md § Config, "A secret is asked for by the command that needs it"): no setup step may tell the owner to run `moi secret set` first. A new secret gets a row in that table, a question that says where the value comes from and what it must be allowed to do, a trial before it is stored where one is possible, and a test.
- **Invented names only.** Tests, fixtures, examples and comments use invented names (`atlas`, `alex`, `example.com`), never the owner's or those of a real server: no real user, hostname, address, serial, id or app of somebody's own. What was learnt on a real server is written as "seen on a real server" (ARCHITECTURE.md § Testing; the `PERSONAL_DENYLIST` check, `scripts/check-personal.py`).
- **Never commit secrets.** Fixtures are redacted and use `FAKE…` tokens; a fixture that gains a credential gets a line in its `secrets` file so the no-leak tests look for it. `scripts/check-secrets.sh` and gitleaks (nightly, whole history) check.
- **Tests live in `tests/`** (`scripts/check-tests-location.sh`); `#[cfg(test)]` inside a module only for pure functions. An `#[ignore]` says why.
- **A new dependency gets a line in ARCHITECTURE.md § Security (Dependencies)** saying why it is worth it, and passes `cargo deny`.
- **A firewall that runs is used where it is, and SELinux stays on** (ARCHITECTURE.md § Firewalls and SELinux). A port is let in through `firewall::ports::Ports`, never by a rule written somewhere else; nothing may close a port moi did not open; never `firewall-cmd --reload`. Files are labelled by the `Host` that writes them, never at a call site; only a directory moi made is labelled for containers (`selinux::label_volume`), never one of the owner's; no message tells anyone to turn SELinux off or make it permissive.
- **Leave nothing behind** (`scripts/check-hygiene.sh`): no TODO/FIXME (open an issue), no `dbg!`/`todo!`, no commented-out code, scratch files, unused fixtures or dependencies, no module that is only a header. No documents besides `README.md`, this file, `ARCHITECTURE.md` and `docs/development.md` (the READMEs under `tests/` describe test data and stay next to it).
- Safe by default applies to new features too: read-only unless configured, destructive steps confirmed, what is replaced is kept (`/var/lib/moi/archive`, `*.pre-moi`), and there is a way back.

### How a change is made

1. Read the section of ARCHITECTURE.md for the area, and the module header of the files you will touch (each names its section).
2. Write the test first, in `tests/<area>.rs`, against a fixture host (below). Then implement.
3. If you had to decide something this file does not say, write the decision and its reason into its section of ARCHITECTURE.md in the same PR. If behaviour users see changed, update `README.md` (and `examples/moi.toml`, `packaging/moi.1`, the completions — regenerated by their tests with `MOI_UPDATE_GOLDEN=1`).

Where things go:
- **A command or flag**: clap definition and handler in `src/cli.rs` (handlers are thin: load config, call the module, format human or `--json` output); the table in § 2 and `tests/cli.rs`; man page and completions goldens. A row in `Command::activity` (its title on a terminal, and why it takes time) and, if it prints data rather than a report, in `Command::reports`.
- **Long work inside a command**: `crate::ui::current().task("…").explain("…")` around it, `.expect(Duration)` when you know about how long it takes, `.count(done, total)` when you know how many things, `.say(…)` for each thing as it happens; end it with `.end(ok, why_not)`. Questions go through `Host::ask`, which already steps the live region aside. See ARCHITECTURE.md § The terminal.
- **A config key**: a getter call in the section's `read` in `src/config/schema.rs` (unknown keys are errors, so nothing else can accept it), its default printed by `config check`; regenerate `examples/moi.toml`. See ARCHITECTURE.md § Config.
- **A snapshot collector**: a `Collector` in `src/snapshot/<area>.rs`, registered in `snapshot::collectors()`; output is `stable` (committed) or `volatile` (ignored); external tools through `snapshot::run_tool` (absent tool = nothing recorded). The atlas snapshot golden changes: regenerate and review. See ARCHITECTURE.md § Snapshot.
- **A check**: a `Check` in `src/checks/<name>.rs`, added in `checks::enabled`, its name in `BUILTIN_CHECKS` (`src/config/schema.rs`), a `[checks.<name>]` section, a monitor row in `monitors` if it reports. See ARCHITECTURE.md § Checks.
- **A program moi needs**: a row in the names table (`src/system/names.rs`) with its package on every family, found in a container of each (a cell may be empty), and a need in the parts table (`src/system/parts.rs`); `tests/e2e/systems-test.sh` then installs it everywhere. Say that it is missing with `names::not_installed`. See ARCHITECTURE.md § The system.
- **A restore phase**: an entry in `PHASES` (`src/restore.rs`) and its function; it must be idempotent, honour `--dry-run`, and say what it would do, also where `Run::crossing` says this machine runs another system than the old server (ARCHITECTURE.md § Rebuilding on another system: no package from the old list, no `/etc` file a package owns here, names through `system::Service`). The dry-run golden changes. See ARCHITECTURE.md § Restore and verify.
- **A line on the screen**: whatever runs or can fail gets one, in the pull request that adds it: a `Service` in `screen::services`, a `Problem` with the command that helps in `screen::problems`, an `Event` in `screen::lately`; what is not broken but the owner's to do or decide, a `Waiting` in `screen::waiting`. What can hang is asked with a time limit, through `screen::turns::ask` where the call has none. The layout follows by itself. See ARCHITECTURE.md § The screen.
- **A daemon job**: `src/daemon/jobs.rs`, with a time limit. See ARCHITECTURE.md § Daemon.

### Tests

The test layers, what each proves and where it runs are in [ARCHITECTURE.md § Testing](ARCHITECTURE.md#testing). `FixtureHost` (`src/host/fixture.rs`, documented in `tests/fixtures/README.md`) is how every test runs against a fixture server instead of the machine.

## 5. Releases

A release is a tag `vX.Y.Z` on `main` whose version equals `version` in `Cargo.toml` (the pipeline refuses otherwise):

```bash
# bump `version` in Cargo.toml (and Cargo.lock: `cargo check`), merge that PR, then on main:
git pull --ff-only && git tag -a vX.Y.Z -m "moi X.Y.Z" && git push origin vX.Y.Z
```

The shared pipeline then (the `[[release]]` in `tests/ci.toml`) runs `static` and `unit`, builds static musl binaries for x86_64 and aarch64 and packages tarballs, `.deb` and `.rpm` (`scripts/package.sh`), verifies them (`scripts/verify-release.sh`), creates the GitHub release with attestations, `SHA256SUMS` and generated notes, and — for a final tag, only when the repository secret `CARGO_REGISTRY_TOKEN` exists — publishes the crate. A tag with a suffix (`vX.Y.Z-rc.1`) is a pre-release. `install.sh` installs the latest release. Details and the reasons: ARCHITECTURE.md § Distribution.

## 6. Non-goals

Multi-server orchestration, a web UI, Kubernetes, non-systemd init (OpenRC may come later), Windows/macOS servers, re-implementing restic, managing application-level settings inside apps.
