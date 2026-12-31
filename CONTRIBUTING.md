# Contributing

Thank you for looking into moi. This page is for whoever changes it, people and AI assistants alike.

- **A bug or an idea:** [open an issue](https://github.com/prabhask5/moi/issues/new/choose). A vulnerability goes through [SECURITY.md](SECURITY.md) instead.
- **A change:** [docs/development.md](docs/development.md) has the setup and every command, [ARCHITECTURE.md](ARCHITECTURE.md) explains how each area works and why, and this page has the rules. For anything larger than a fix, open an issue first, so that nobody builds what has no place here ([Non-goals](#6-non-goals)).
- A change comes as a pull request with its test. CI runs on it, and `ci / required` must pass.

Three rules matter more than the rest:

1. **Never run moi or its tests against your own system.** Every access to the machine goes through `host::Host`, and a test gives it an invented server from `tests/fixtures/hosts/`.
2. **Text is part of the product.** What moi prints is plain, exact, and says what to do next.
3. When the code and this page disagree, fix one of them in the same change.

moi is released under the [MIT license](LICENSE); a contribution is made under the same terms.

## 1. What it is

**moi** is a single Rust binary that runs a Linux server's infrastructure: it watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs the health checks, keeps Uptime Kuma in sync, backs up what matters off-site, and rebuilds the whole server on new hardware with one command, proving afterwards that the rebuild survives a reboot.

It replaces the pile of cron jobs, shell scripts and one-off systemd units that self-hosted servers accumulate. The reference server of the tests is an invented homelab, **atlas** (the fixture `tests/fixtures/hosts/atlas/`, the server of `examples/homelab.toml`); every feature must work on *any* Linux server with systemd, configured only through `moi.toml`.

Crate: `cestmoi` (crates.io). Binary: `moi`. License: MIT. Rust stable, edition 2024.

Product pillars, used to break ties:

1. **Never lose identity, never back up the fungible.** Configs, databases and app state are the server's identity and are backed up and restorable. Media libraries, downloads, rebuildable VMs, images and caches are fungible: never backed up, never reported as gaps once declared.
2. **Add and remove, never migrate.** moi makes its own thing, then removes the old one: no code detects, converts or takes over an older setup. What moi made, it keeps in sync and cleans up without asking. What moi did not make is removed only after a question, which `--yes` never answers; without a terminal nothing of this kind is removed. The one exception is what is left over and nobody's (ARCHITECTURE.md § Cleanup): what can no longer work or is only cache goes with the daily cleanup, into moi's archive first, and what holds data once an off-site backup holds it, each a change with its undo; what still works is asked about once. An app that already runs is used where it is: using it means adding entries, not converting what it holds.
3. **Fast and quiet.** One long-running daemon, no process-per-check. Reads the kernel and the Docker API directly. A full check cycle costs milliseconds; idle cost is near zero. Budgets are enforced in CI (ARCHITECTURE.md § Performance).
4. **Safe by default.** Read-only unless told otherwise. Destructive actions (formatting a disk, applying a firewall over SSH, overwriting files, deleting anything) need an explicit confirmation, keep a backup of what they replace, and can be rolled back.
5. **Truthful output.** Health messages are precise and stable (other tools and humans parse them); the context file states only what was observed, with secrets redacted.

## 2. Commands

`moi` alone is the screen. The commands: `init`, `snapshot`, `log`, `diff`, `context`, `notes`, `audit`, `clean`, `keep`, `data`, `check`, `monitors`, `backup`, `push`, `pull`, `restore`, `verify`, `archive`, `undo`, `update`, `updates`, `boot`, `recovery-card`, `daemon`, `status`, `doctor`, `firewall`, `completions`, `config`, `secret`, `devbox`, `route`, `certificate`, `cloudflare`, `apps`, `exposure`, `metrics`, `adguard`, `app`, `mcp`, `uninstall`. **What each does, with every flag, is the table in [docs/commands.md](docs/commands.md)**: read the row of a command before you change it, and change the row with it. The clap definitions in `src/cli.rs` are the authority; `tests/suite/cli.rs` holds every command to that table.

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`), `--json`, `--quiet`. A command that needs root (all but `moi` alone, `completions`, `config path` and `man`), run by another user, starts itself again through `sudo` (`src/elevate.rs`; `MOI_NO_SUDO=1` turns it off). Exit codes: `0` ok, `1` the command worked and found problems (check, audit, verify), `2` usage, configuration or runtime error.

## 3. Architecture

The module map, the files moi keeps on a server, and how each area behaves and why are in [ARCHITECTURE.md](ARCHITECTURE.md). The rules the architecture rests on:

- **Every OS interaction goes through `host::Host`** so every feature is testable against fixtures in `tests/fixtures/`. A test never reads the real `/proc`, `/etc` or Docker socket.
- No async runtime. The daemon is a loop sleeping on a channel with one thread per running job; outbound HTTP (`net`) is blocking, and so is Kuma's socket.io client, which uses the long-polling transport on top of it. The Docker API client is blocking (local socket, one short request per connection; the daemon follows the event stream on its own thread). Collectors may use rayon or tokio tasks; pick one per module and say why in a comment.
- External tools moi shells out to on purpose: `restic` (backups), `smartctl`, `journalctl -k` (kernel log for checks and the `network_hang` trigger), `ethtool -r` (heal: resetting a network card that hangs), `iptables` / `iptables-save/restore` (and `ip6tables…`) / `nft`, `firewall-cmd` and `ufw` (the firewall that is in charge, where one runs: asked, and a port let in or taken out again), `restorecon`, `chcon` and `semanage fcontext` (SELinux: the label of its place for what moi wrote, and `container_file_t` for a directory moi made for a container), `curl` (a repository file the names table names, before installing from it), `systemd-run` (the firewall's rollback timer), `cloudflared` (downloaded in a pinned version, run only by `moi-tunnel.service`), `lego` (downloaded in a pinned version: the certificate for the names at home, its proof made by moi), `uname -m` (which build of them), `useradd`/`userdel` (the system users of moi-app and Beszel's agent), the system's package manager through `system::packages` (`apt-get`, `dnf`, `pacman -S`, `zypper`: installing what a part needs after a yes, and in `moi restore`; reading goes through their files, with `rpm -qa` only where the RPM database is not SQLite), `sshd -t` (read-only: `moi restore` tries the configuration it put back), `tmux` (the session of Terminal in moi's app: moi is its client in control mode), `kill` (a client of that session which a service before this one left), `pg_dumpall`/`mysqldump` (inside containers via Docker exec), `docker compose up -d` (heal and boot: Compose has no API), `systemctl show` / `systemctl disable --now` and `journalctl -t CRON` / `--vacuum-size` (the cleanup: what starts a unit and when it last ran; removing what the user said), the package managers' own list of packages nothing needs (through `system::packages`), `docker run --rm --network … nc -z` (`moi verify`'s `boot.reach` probes: a throwaway container on the network is the only honest test that it reaches a service), `docker export -o` and `incus export` (the cleanup: a stopped container's files and a stopped VM as one file beside moi's state, for the next off-site backup to hold before either is removed), `restic restore` (the undo of data the cleanup removed, from the backup that holds it), `docker pull`, `docker tag`, `docker rm -f` and `docker compose up -d --no-deps --pull never`, with `cp -a` and `mv -T` for what an app keeps (the updates: the user's own registry logins and compose files are the CLI's to read), `docker volume create`, `docker import` and `incus import` (that undo: the volume, the container's files as an image, the VM made again), `incus delete` (the cleanup: a VM that is not devbox's, once a backup holds it), `tar -xzf` (the undo that puts back what an archive of the cleanup holds), `incus`; and for snapshots the read-only system tools `systemctl`, `ip`, `ss`, `resolvectl`, `lsblk`, `blkid`, LVM/mdadm/zfs/btrfs, `ufw`/`fail2ban-client`/`cscli`, `tailscale`, `wg`. Each is optional and feature-detected (`snapshot::run_tool`): absent means "nothing to record", never an error.
- Errors: `thiserror` in the library, `anyhow`-style context only at the CLI edge. User-facing errors say what to do next.
- No `unsafe` without a comment proving it is needed. `#![forbid(unsafe_code)]` unless a module opts out explicitly.
- Output that other systems consume (Kuma messages, `--json`) is covered by golden tests; changing it is a breaking change.

## 4. Development

```bash
cargo run -- --help
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check        # the binary against a fixture server
MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot   # … with somewhere to write
MOI_UPDATE_GOLDEN=1 cargo test --test suite <file>::<test> -- --exact         # rewrite the golden files that test compares with; review the diff
```

Toolchain: Rust stable, MSRV in `Cargo.toml` (`rust-version`, built in CI). Formatting `rustfmt` (`rustfmt.toml`), lints `clippy -D warnings` with the lint set in `Cargo.toml`, dependency policy `cargo deny` (`deny.toml`: permissive licenses only, no git dependencies). macOS is fine for development: nothing in the tests needs Linux, because nothing in them touches the machine.

### Hard rules

- **Never run moi, tests or scripts against the real system of the machine you are on** (no real `/etc`, `/proc`, Docker socket, `systemctl`, `iptables`). Tests use `FixtureHost`; what needs a real machine runs in CI containers and VMs.
- **Every fact moi reads has one source and one function that reads it** (docs/sources.md).
- **Only `src/system*` knows the distribution** (ARCHITECTURE.md § The system). No other file looks for `apt-get`, `rpm` or `/var/lib/dpkg`, names a package, or runs a package manager: it asks `system::detect`, the names table (`system/names.rs`) and the parts table (`system/parts.rs`). A file whose ownership is unknown or in doubt counts as the system's. Never `pacman -Sy <package>`; never a package manager's command in a snapshot.
- **Every OS interaction goes through `host::Host`** (§ 3). A new kind of access is a new trait method with a `RealHost` and a `FixtureHost` implementation, never a direct call.
- **Never weaken a check case** to make it pass: the messages of `resources`, `storage` and `services` are a contract with monitors and people (ARCHITECTURE.md § Checks; `tests/check-cases/`). An `expected` file changes only with a change of the message that the pull request names as breaking.
- **No command looks hung, and plain output never changes.** Long work shows on a terminal through `crate::ui`, which is devbox's module `devbox_core::ui` (ARCHITECTURE.md § The terminal): a spinner, a bar and the time left, the latest mid-message, a plain-words reason. It draws on stderr only when that is a terminal and colours stdout only when that is one, so piped output and `--json` stay byte for byte what the golden tests hold. Tests call `cli::execute`, which never draws. A change to how the terminal looks is a change in devbox, released as its crates, then taken up here.
- **`moi devbox` runs devbox's own commands** (`devbox_core::commands`, through `devbox::run`): their questions, steps and text are devbox's. What moi adds lives in `src/devbox.rs` as moi's part (`UpExtras`: the "Devbox Updates" monitor; the firewall manager; the records afterwards). Never copy a flow from devbox into moi; if moi needs it to differ, the change goes into devbox's `Front`/`UpExtras` first (ARCHITECTURE.md § devbox).
- **Output that other systems read is a contract**: Kuma messages, `--json`, CONTEXT.md's structure. Golden files pin them; changing one is a breaking change and is said so in the PR.
- **A command asks for the secrets it needs, at the moment it needs them** (ARCHITECTURE.md § Config, "A secret is asked for by the command that needs it"): no setup step may tell the user to run `moi secret set` first. A new secret gets a row in that table, a question that says where the value comes from and what it must be allowed to do, a trial before it is stored where one is possible, and a test.
- **Invented names only.** Tests, fixtures, examples and comments use invented names (`atlas`, `alex`, `example.com`), never the user's or those of a real server: no real user, hostname, address, serial, id or app of somebody's own. What a real server taught is written as a fact about the tool it concerns, with invented names (ARCHITECTURE.md § Testing; CI's `PERSONAL_DENYLIST` check).
- **Never commit secrets.** Fixtures are redacted and use `FAKE…` tokens; a fixture that gains a credential gets a line in its `secrets` file so the no-leak tests look for it. CI checks (gitleaks; the whole history at night).
- **Tests live in `tests/`** (CI's `sync` check fails on one that nothing runs); `#[cfg(test)]` inside a module only for pure functions. An `#[ignore]` says why.
- **A new dependency gets a line in ARCHITECTURE.md § Security (Dependencies)** saying why it is worth it, and passes `cargo deny`.
- **A firewall that runs is used where it is, and SELinux stays on** (ARCHITECTURE.md § Firewalls and SELinux). A port is let in through `firewall::ports::Ports`, never by a rule written somewhere else; nothing may close a port moi did not open; never `firewall-cmd --reload`. Files are labelled by the `Host` that writes them, never at a call site; only a directory moi made is labelled for containers (`selinux::label_volume`), never one of the user's; no message tells anyone to turn SELinux off or make it permissive.
- **Leave nothing behind** (`standards run hygiene`; moi's own words are `[hygiene]` in `tests/ci.toml`): no TODO/FIXME (open an issue), no `dbg!`/`todo!`, no commented-out code, scratch files, unused fixtures or dependencies, no module that is only a header. No working notes: code, docs and tests describe moi as it is, and never name a test round, a finding's code, a pull request, who decided something or when, or what an earlier version did (a line that needs such a word for what it is about ends with `words-ok: <reason>`). No documents besides `README.md`, `CONTRIBUTING.md` (which `CLAUDE.md` only names), `SECURITY.md`, `ARCHITECTURE.md` with `docs/architecture/`, `docs/guide.md`, `docs/commands.md`, `docs/api.md`, `docs/development.md`, `docs/cli-text.md` and `docs/sources.md` (the READMEs under `tests/` describe test data and stay next to it).
- **Every question, every step the user takes elsewhere and every change goes through `src/talk.rs`**, which is devbox's `talk` re-exported with only where moi keeps the changes (`store`, `stored`), and `Host` is devbox's `talk::Terminal` (ARCHITECTURE.md § How moi talks): a `Question` with Now, If yes, If no and Undo in the user's own names; `Steps` for what is done at Cloudflare, on the router, a phone or another app, checked against the vendor's current documentation; `talk::changed` for whatever moi changes, in commands and in the daemon, so that it is shown, summed up and kept for `moi log`. `tests/suite/talk.rs` fails on a question that bypasses the type. A new or changed string gets its line in `docs/cli-text.md`.
- **The demo is the live app** (ARCHITECTURE.md § The app, The demo; `tests/pages/over.spec.ts`). No style, condition, word or row of the app is there, gone or different because it is the demo; only its data is invented. What the demo adds lies over the page, takes no room of it and folds into the one dot in the page's margin, under which nothing is read or touched. It stays as light or dark as the viewer has it, on every frame. Where one of these cannot be met, ask with a picture; never make an exception.
- Safe by default applies to new features too: read-only unless configured, destructive steps confirmed, what is replaced is kept (`/var/lib/moi/archive`, `*.pre-moi`), and there is a way back.

### How a change is made

1. Read the area's file in `docs/architecture/` (ARCHITECTURE.md is its index: "ARCHITECTURE.md § Backup" is `docs/architecture/backup.md`), and the module header of the files you will touch (each names its section).
2. Write the test first, in `tests/suite/<area>.rs` (a new file gets its `mod` line in `tests/suite/main.rs`), against a fixture host (below). Then implement.
3. If you had to decide something this page does not say, write the decision and its reason into the area's file in `docs/architecture/` in the same PR. If behaviour users see changed, update `docs/guide.md`, and `README.md` where it speaks of it (and `examples/moi.toml`, `packaging/moi.1`, the completions — regenerated by their tests with `MOI_UPDATE_GOLDEN=1`).

Where things go:
- **A command or flag**: clap definition and handler in `src/cli.rs` (handlers are thin: load config, call the module, format human or `--json` output); the table in `docs/commands.md`, the list in § 2 and `tests/suite/cli.rs`; man page and completions goldens. A row in `Command::activity` (its title on a terminal, and why it takes time) and, if it prints data rather than a report, in `Command::reports`.
- **Long work inside a command**: `crate::ui::current().task("…").explain("…")` around it, `.expect(Duration)` when you know about how long it takes, `.count(done, total)` when you know how many things, `.say(…)` for each thing as it happens; end it with `.end(ok, why_not)`. Questions go through `Host::ask`, which already steps the live region aside. See ARCHITECTURE.md § The terminal.
- **A config key**: a getter call in the section's `read` in `src/config/schema.rs` (unknown keys are errors, so nothing else can accept it), its default printed by `config check`; regenerate `examples/moi.toml`. See ARCHITECTURE.md § Config.
- **A snapshot collector**: a `Collector` in `src/snapshot/<area>.rs`, registered in `snapshot::collectors()`; output is `stable` (committed) or `volatile` (ignored); external tools through `snapshot::run_tool` (absent tool = nothing recorded). The atlas snapshot golden changes: regenerate and review. See ARCHITECTURE.md § Snapshot.
- **A check**: a `Check` in `src/checks/<name>.rs`, added in `checks::enabled`, its name in `BUILTIN_CHECKS` (`src/config/schema.rs`), a `[checks.<name>]` section, a monitor row in `monitors` if it reports. See ARCHITECTURE.md § Checks.
- **A program moi needs**: a row in the names table (`src/system/names.rs`) with its package on every family, found in a container of each (a cell may be empty), and a need in the parts table (`src/system/parts.rs`); `tests/e2e/systems-test.sh` then installs it everywhere. Say that it is missing with `names::not_installed`. See ARCHITECTURE.md § The system.
- **A restore phase**: an entry in `PHASES` (`src/restore.rs`) and its function; it must be idempotent, honour `--dry-run`, and say what it would do, also where `Run::crossing` says this machine runs another system than the old server (ARCHITECTURE.md § Rebuilding on another system: no package from the old list, no `/etc` file a package owns here, names through `system::Service`). The dry-run golden changes. See ARCHITECTURE.md § Restore and verify.
- **A line on the screen**: whatever runs or can fail gets one, in the pull request that adds it: a `Service` in `screen::services`, a `Problem` with the command that helps in `screen::problems`, an `Event` in `screen::lately`; what is not broken but the user's to do or decide, a `Waiting` in `screen::waiting`. What can hang is asked with a time limit, through `screen::turns::ask` where the call has none. The layout follows by itself. See ARCHITECTURE.md § The screen.
- **A daemon job**: `src/daemon/jobs.rs`, with a time limit. See ARCHITECTURE.md § Daemon.

### Tests

The test layers, what each proves and where it runs are in [ARCHITECTURE.md § Testing](ARCHITECTURE.md#testing). `FixtureHost` (`src/host/fixture.rs`, documented in `tests/fixtures/README.md`) is how every test runs against a fixture server instead of the machine.

## 5. Releases

A release is asked for, and standards makes it from `main` (`[release]` in `tests/ci.toml`):

```bash
standards release minor        # or patch, major, pre; or the Run workflow button of CI on GitHub
```

Nobody writes a version down: it is worked out from the tags and stamped into what is built. The version in `Cargo.toml` is the lowest the next release may have, so a new major is started by raising it in the pull request that breaks something.

Which number changes (the same rule as devbox's, whose `devbox-core` moi builds on):

- **patch** (`1.0.Z`): a fix. No command, flag, configuration key or output that other systems read is added, removed or changed.
- **minor** (`1.Y.0`): something new that breaks nothing: a command, a flag, a configuration key with a default, a field added to `--json`.
- **major** (`X.0.0`): a contract breaks: a command, flag or configuration key is removed or renamed, or output that other systems read (Kuma's messages, `--json`, CONTEXT.md's structure) changes in a way a reader must follow.

There is no changelog file: the notes of a release on GitHub are generated from its pull requests, and the code and the docs describe moi as it is.

All suites run first, the virtual machines included. Then the static musl binaries for x86_64 and aarch64, tarballs, `.deb` and `.rpm`, `SHA256SUMS`, attestations, the crate, and the release on GitHub; `install.sh` installs the latest one. `pre` makes a pre-release. Details and the reasons: ARCHITECTURE.md § Distribution.

## 6. Non-goals

Multi-server orchestration, Kubernetes, non-systemd init (OpenRC may come later), Windows/macOS servers, re-implementing restic, managing application-level settings inside apps.

moi's app (ARCHITECTURE.md § The app) is optional, off until the user turns it on, and does nothing that the terminal can't: every button is a command.

This app follows [Apps for one person](https://github.com/prabhask5/standards/blob/main/docs/one-person-apps.md), as one that runs things. What it does otherwise: a forgotten passcode has a command on the server (`moi app passcode`) and no variable, since moi is no container; what is risky asks for the passcode or a passkey each time, also when a token asks, because a button of moi's reaches the whole server; and there is no *Connection*, since nothing of it is kept anywhere else.
