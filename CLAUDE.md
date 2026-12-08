# moi

For whoever works on moi, human or AI. `README.md` is for the people who use moi; this file is what moi is, its commands, the rules, and how it is developed and released. [`ARCHITECTURE.md`](ARCHITECTURE.md) is how moi works and why: the module map, every area in depth with its decisions, the test layers and its limits; [`docs/development.md`](docs/development.md) is setup and every command. When the code and this file disagree, fix one of them in the same change.

## 1. What it is

**moi** is a single Rust binary that runs a Linux server's infrastructure: it watches everything on the machine, keeps a versioned record of the whole setup, writes an always-current description of the server for AI assistants, runs the health checks, keeps Uptime Kuma in sync, backs up what matters off-site, and rebuilds the whole server on new hardware with one command, proving afterwards that the rebuild survives a reboot.

It replaces the pile of cron jobs, shell scripts and one-off systemd units that self-hosted servers accumulate. The first real user is a homelab called **cestmoi** (its redacted shape is the fixture `tests/fixtures/hosts/cestmoi/`); every feature must work on *any* Linux server with systemd, set up only by answering `moi init`.

Crate: `cestmoi` (crates.io). Binary: `moi`. License: MIT. Rust stable, edition 2024.

Product pillars, used to break ties:

1. **Never lose identity, never back up the fungible.** Configs, databases and app state are the server's identity and are backed up and restorable. Media libraries, downloads, rebuildable VMs, images and caches are fungible: never backed up, never reported as gaps once declared.
2. **One way to run a server.** moi sets up its own tools, proves them, then removes what is not moi's, the system's or a workload's, and only what the owner approved.
3. **Fast and quiet.** One long-running daemon, no process-per-check. Reads the kernel and the Docker API directly. A full check cycle costs milliseconds; idle cost is near zero. Budgets are enforced in CI (ARCHITECTURE.md § Performance).
4. **Safe by default.** Read-only unless told otherwise. Destructive actions (formatting a disk, applying a firewall over SSH, overwriting files, deleting anything) need an explicit confirmation, keep a backup of what they replace, and can be rolled back.
5. **Truthful output.** Health messages are precise and stable (other tools and humans parse them); the context file states only what was observed, with secrets redacted.

## 2. Commands

| Command | What it does |
|---|---|
| `moi init [--dry-run] [--yes]` | The one place to set moi up and to change it: look at the server, ask (a walkthrough the first time, each section in one line afterwards), write `/etc/moi/moi.toml`, install `moi.service`, apply the firewall, prove the tools, remove what is not moi's, the system's or a workload's after approval at the terminal, verify and report. Repairs a `moi.toml` that does not load. `--dry-run` prints the configuration, the steps and the removal list; `--yes` answers the setup questions and never approves a removal |
| `moi snapshot` / `moi log` / `moi diff [rev]` | Capture full server state into the versioned state dir; show history |
| `moi context` / `moi notes` | Regenerate `CONTEXT.md`; edit the owner's notes merged into it |
| `moi context share [--ttl 1h]` | Expiring link to CONTEXT.md (private R2 bucket, presigned) for pasting into AI chats; the first one asks for the bucket and its keys, tries them and writes `[context.share]` |
| `moi audit` | Gaps: not backed up, not restorable, lost on reboot, data on the wrong disk |
| `moi check [name] [--push]` / `moi check storage --ack [disk]` | Run health checks (built-in + custom) and print/push results; `--ack` makes the disks' current SMART counters (and a failed self-test) their new baseline |
| `moi monitors sync [--dry-run] [--prune-orphans [--yes]]` | Bind by name or create Uptime Kuma monitors for checks, containers, backups, and keep the bound ones as moi wants them (never the token or the history); name orphans (others' monitors whose target is gone) and, with `--prune-orphans`, delete them after confirmation with a copy in the archive |
| `moi backup [--dry-run]` | Database dumps + identity data → local archive → restic off-site (+ state bundle) |
| `moi push` / `moi pull` | Upload/download the encrypted state bundle |
| `moi restore` / `moi verify` | Phased rebuild on new hardware; post-reboot verification |
| `moi daemon` | The service: scheduler, watcher, checks, heal actions, boot tasks, backups |
| `moi status` | What the daemon runs and when (asked over `/run/moi.sock`) |
| `moi firewall {apply,diff,status}` | The managed firewall chains: apply atomically (rolled back over SSH unless confirmed), compare, report |
| `moi completions {bash,zsh,fish}` | Shell completion script |
| `moi config check` | Validate config + secrets, print the effective config |
| `moi secret {set,list,unset}` | Put a secret into `secrets.toml` (no echo, `--stdin`, `--from-file`) keeping its comments; list keys with the settings that use them, `unused` and `missing` (exit 1); remove one |
| `moi devbox {up [--release T] [--no-install],down,update,status,doctor,password}` | Set up, update and run a [devbox](https://github.com/prabhask5/devbox) VM through devbox's library, with moi's firewall, monitors and records, and (with a Cloudflare token) the SSH host's DNS record, kept current by the daemon |
| `moi devbox ssh keys [add <file\|key line\|-> [--name N] \| pair [--name N] \| remove <name\|fingerprint>]` / `moi devbox ssh connect [--name N] [--port P]` / `moi devbox ssh status` | SSH to the devbox VM (not the server): the keys the gateway's SSH server lets in (`-` reads one from stdin; `pair` lets the phone in through a one-time link), the block a computer pastes, and how it stands |
| `moi devbox ntfy {show,test,rotate}` | Where devbox's pushes to the owner's phone go: how to subscribe, a test push, a new topic |
| `moi ssh {up,status,connect,authorize,confirm,down}` | SSH to the server itself from anywhere: a Cloudflare Tunnel of its own (`moi-ssh-<hostname>`), its connector as a host service, its ingress and DNS, the `ssh` check; prints the one command for a computer (an SSH `Host` block whose `ProxyCommand` is Cloudflare's `cloudflared access ssh`); `down` removes what `up` made |
| `moi uninstall [--purge]` | Remove moi and nothing more: the service, the context copies; `--purge` also the state directory, after the server's name is typed |

Global flags: `--config` (`MOI_CONFIG`), `--secrets` (`MOI_SECRETS`), `--json`, `--quiet`. A command that needs root (all but `completions`, `config path` and `man`), run by another user, starts itself again through `sudo` (`src/elevate.rs`; `MOI_NO_SUDO=1` turns it off). Exit codes: `0` ok, `1` the command worked and found problems (check, audit, verify), `2` usage, configuration or runtime error. The clap definitions in `src/cli.rs` are the authority; `tests/cli.rs` holds every command to this table.

## 3. Architecture

The module map, the files moi keeps on a server, and how each area behaves and why are in [ARCHITECTURE.md](ARCHITECTURE.md). The rules the architecture rests on:

- **Every OS interaction goes through `host::Host`** so every feature is testable against fixtures in `tests/fixtures/`. A test never reads the real `/proc`, `/etc` or Docker socket.
- No async runtime. The daemon is a loop sleeping on a channel with one thread per running job; outbound HTTP (`net`) is blocking, and so is Kuma's socket.io client, which uses the long-polling transport on top of it. The Docker API client is blocking (local socket, one short request per connection; the daemon follows the event stream on its own thread). Collectors may use rayon or tokio tasks; pick one per module and say why in a comment.
- External tools moi shells out to on purpose: `restic` (backups), `smartctl`, `journalctl -k` (kernel log for checks), `iptables` / `iptables-save/restore` (and `ip6tables…`) / `nft`, `systemd-run` (the firewall's and `moi ssh`'s rollback timers), `cloudflared` (`service install`), `apt-get` (installing cloudflared after confirmation), `sshd -T` (read-only), `pg_dumpall`/`mysqldump` (inside containers via Docker exec), `docker compose up -d` (heal and boot: Compose has no API), `docker run --rm --network … nc -z` (`moi verify`'s `boot.reach` probes: a throwaway container on the network is the only honest test that it reaches a service), `incus`; and for snapshots the read-only system tools `systemctl`, `ip`, `ss`, `resolvectl`, `lsblk`, `blkid`, LVM/mdadm/zfs/btrfs, `ufw`/`fail2ban-client`/`cscli`, `tailscale`, `wg`. Each is optional and feature-detected (`snapshot::run_tool`): absent means "nothing to record", never an error.
- Errors: `thiserror` in the library, `anyhow`-style context only at the CLI edge. User-facing errors say what to do next.
- No `unsafe` without a comment proving it is needed. `#![forbid(unsafe_code)]` unless a module opts out explicitly.
- Output that other systems consume (Kuma messages, `--json`) is covered by golden tests; changing it is a breaking change.

## 4. Development

```bash
cargo test                                   # unit + integration tests, on fixture servers only
scripts/ci.sh                                # everything CI's required jobs run: location/secret/hygiene checks, fmt, clippy, tests, links, budgets
cargo run -- --help
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check        # the binary against a fixture server
MOI_ROOT=tests/fixtures/hosts/cestmoi MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot   # … with somewhere to write
MOI_UPDATE_GOLDEN=1 cargo test --test <name> # rewrite the golden files a test compares with; review the diff
```

Toolchain: Rust stable, MSRV in `Cargo.toml` (`rust-version`, built in CI). Formatting `rustfmt` (`rustfmt.toml`), lints `clippy -D warnings` with the lint set in `Cargo.toml`, dependency policy `cargo deny` (`deny.toml`: permissive licenses only, no git dependencies). macOS is fine for development: nothing in the tests needs Linux, because nothing in them touches the machine.

### Hard rules

- **Never run moi, tests or scripts against the real system of the machine you are on** (no real `/etc`, `/proc`, Docker socket, `systemctl`, `iptables`). Tests use `FixtureHost`; what needs a real machine runs in CI containers and VMs.
- **Every OS interaction goes through `host::Host`** (§ 3). A new kind of access is a new trait method with a `RealHost` and a `FixtureHost` implementation, never a direct call.
- **Never weaken a check message case** to make it pass: the messages of `resources`, `storage` and `services` are a contract with monitors and people (ARCHITECTURE.md § Checks; `tests/check-cases/`). An `expected` file changes only with a change of the message that the pull request names as breaking.
- **No command looks hung, and plain output never changes.** Long work shows on a terminal through `crate::ui`, which is devbox's module `devbox_core::ui` (ARCHITECTURE.md § The terminal): a spinner, a bar and the time left, the latest mid-message, a plain-words reason. It draws on stderr only when that is a terminal and colours stdout only when that is one, so piped output and `--json` stay byte for byte what the golden tests hold. Tests call `cli::execute`, which never draws. A change to how the terminal looks is a change in devbox, released as its crates, then taken up here.
- **`moi devbox` runs devbox's own commands** (`devbox_core::commands`, through `devbox::run`): their questions, steps and text are devbox's. What moi adds lives in `src/devbox.rs` as moi's part (`UpExtras`: the DNS record, the "Devbox updates" monitor; the firewall manager; the records afterwards). Never copy a flow from devbox into moi; if moi needs it to differ, the change goes into devbox's `Front`/`UpExtras` first (ARCHITECTURE.md § devbox).
- **Output that other systems read is a contract**: Kuma messages, `--json`, CONTEXT.md's structure, `moi ssh connect`'s command. Golden files pin them; changing one is a breaking change and is said so in the PR.
- **Nobody ever has to edit a file.** Every setting a person needs can be set and changed by answering questions in the terminal: in a section of `moi init`, under that section's "advanced" question, or by the command that needs it. `moi.toml`, `secrets.toml` and the firewall rules files stay readable and a hand edit stays valid, but no step, error, audit finding, document or upgrade may require one: name the command instead (`scripts/check-hygiene.sh` refuses the wording). A new config key gets a place in the table of ARCHITECTURE.md § Init; a new question is written with `init::questions` (what it is, why, where to find the value, the default, what is off if skipped), tries the answer where it can, and gets a line in a transcript under `tests/fixtures/expected/init/`.
- **A command asks for the secrets it needs, at the moment it needs them** (ARCHITECTURE.md § Config, "A secret is asked for by the command that needs it"): no setup step may tell the owner to run `moi secret set` first. A new secret gets a row in that table, a question that says where the value comes from and what it must be allowed to do, a trial before it is stored where one is possible, and a test.
- **Never commit secrets.** Fixtures are redacted and use `FAKE…` tokens; a fixture that gains a credential gets a line in its `secrets` file so the no-leak tests look for it. `scripts/check-secrets.sh` and gitleaks (nightly, whole history) check.
- **Tests live in `tests/`** (`scripts/check-tests-location.sh`); `#[cfg(test)]` inside a module only for pure functions. An `#[ignore]` says why.
- **A new dependency gets a line in ARCHITECTURE.md § Security (Dependencies)** saying why it is worth it, and passes `cargo deny`.
- **Leave nothing behind** (`scripts/check-hygiene.sh`): no TODO/FIXME (open an issue), no `dbg!`/`todo!`, no commented-out code, scratch files, unused fixtures or dependencies, no module that is only a header. No documents besides `README.md`, this file, `ARCHITECTURE.md` and `docs/development.md` (the READMEs under `tests/` describe test data and stay next to it).
- Safe by default applies to new features too: read-only unless configured, destructive steps confirmed, what is replaced or removed is kept (`/var/lib/moi/archive`, `*.pre-moi`).

### How a change is made

1. Read the section of ARCHITECTURE.md for the area, and the module header of the files you will touch (each names its section).
2. Write the test first, in `tests/<area>.rs`, against a fixture host (below). Then implement.
3. If you had to decide something this file does not say, write the decision and its reason into its section of ARCHITECTURE.md in the same PR. If behaviour users see changed, update `README.md` (and `examples/moi.toml`, `packaging/moi.1`, the completions — regenerated by their tests with `MOI_UPDATE_GOLDEN=1`).
4. `cargo fmt --all`, `scripts/ci.sh` green (check its exit code, not its last lines), then a PR to `main`. The ruleset requires `ci / required` (the shared pipeline, stages in `tests/ci.toml`); PRs are squash-merged.

Where things go:
- **A command or flag**: clap definition and handler in `src/cli.rs` (handlers are thin: load config, call the module, format human or `--json` output); the table in § 2 and `tests/cli.rs`; man page and completions goldens. A row in `Command::activity` (its title on a terminal, and why it takes time) and, if it prints data rather than a report, in `Command::reports`.
- **Long work inside a command**: `crate::ui::current().task("…").explain("…")` around it, `.expect(Duration)` when you know about how long it takes, `.count(done, total)` when you know how many things, `.say(…)` for each thing as it happens; end it with `.end(ok, why_not)`. Questions go through `Host::ask`, which already steps the live region aside. See ARCHITECTURE.md § The terminal.
- **A config key**: a getter call in the section's `read` in `src/config/schema.rs` (unknown keys are errors, so nothing else can accept it), its default printed by `config check`; regenerate `examples/moi.toml`; and where `moi init` asks for it (ARCHITECTURE.md § Init, the table). See ARCHITECTURE.md § Config.
- **A snapshot collector**: a `Collector` in `src/snapshot/<area>.rs`, registered in `snapshot::collectors()`; output is `stable` (committed) or `volatile` (ignored); external tools through `snapshot::run_tool` (absent tool = nothing recorded). The cestmoi snapshot golden changes: regenerate and review. See ARCHITECTURE.md § Snapshot.
- **A check**: a `Check` in `src/checks/<name>.rs`, added in `checks::enabled`, its name in `BUILTIN_CHECKS` (`src/config/schema.rs`), a `[checks.<name>]` section, a monitor row in `monitors` if it reports. See ARCHITECTURE.md § Checks.
- **A restore phase**: an entry in `PHASES` (`src/restore.rs`) and its function; it must be idempotent, honour `--dry-run`, and say what it would do. The dry-run golden changes. See ARCHITECTURE.md § Restore and verify.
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
