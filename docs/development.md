# Development

How to build moi, test it and change it. How each area works and why is in [ARCHITECTURE.md](../ARCHITECTURE.md); the rules in [CLAUDE.md](../CLAUDE.md).

## Setup

Rust stable (the toolchain file pins the channel; the minimum version is `rust-version` in `Cargo.toml`). Python 3 for the link check. Docker only for the integration tests. macOS is fine: nothing in the tests needs Linux, because nothing in them touches the machine.

```bash
git config core.hooksPath .githooks   # test locations, hygiene, rustfmt and links before every push
cargo test                            # every test, on fixture servers only
```

**Never run moi, its tests or its scripts against the real system of the machine you are on.** Every OS access goes through `host::Host`; the tests give it a fixture server from `tests/fixtures/hosts/`, and so can you:

```bash
MOI_ROOT=tests/fixtures/hosts/minimal cargo run -- config check                                   # read-only
MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot      # with somewhere to write
```

## Commands

| Command                                           | What it does                                                                          |
| ------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `cargo test`                                      | Unit, fixture, check-case and mutation tests                                          |
| `MOI_UPDATE_GOLDEN=1 cargo test --test <name>`    | Rewrite the golden files a test compares with; review the diff                        |
| `scripts/ci.sh`                                   | Everything the required stages run: location, secret and hygiene checks, fmt, clippy, tests, links, budgets |
| `cargo fmt --all` / `cargo clippy --all-targets --all-features -- -D warnings` | Formatting and lints                            |
| `cargo deny check`                                | Licenses, advisories, sources (`deny.toml`); CI checks advisories nightly             |
| `scripts/budgets.sh`                              | The release build against `budgets.toml`                                              |
| `scripts/it-services.sh up` then `eval "$(scripts/it-services.sh env)" && cargo test -- --ignored` | The integration tests against real Uptime Kuma 1.23 and 2.x, Postgres, an S3 server, Traefik 3 and Nginx Proxy Manager, AdGuard Home beside a DHCP server, Pebble with the pinned lego, a small UPnP gateway and two of Beszel's hubs (`env` also prints the knobs that point moi's certificate at Pebble: `MOI_LEGO`, `MOI_ACME_SERVER`, `MOI_ACME_CA`, `MOI_ACME_RESOLVERS`, `MOI_ACME_WAIT`, `MOI_EXE`, `MOI_CF_API_URL`; `down` removes them; `systemd-socket-activate` must be there for `tests/beszel_it.rs`; restic must be installed; `proxies` instead of `up` starts only the two proxies and their web server, for `tests/proxy_it.rs`) |
| `scripts/check-tests-location.sh`, `scripts/check-secrets.sh`, `scripts/check-hygiene.sh` (with `PERSONAL_DENYLIST` set, also `scripts/check-personal.py`: no name of a real person or server), `python3 scripts/check-links.py` | The repository checks (the last also checks every `ARCHITECTURE.md §` citation in the code) |
| `tests/e2e/run.sh <moi binary>`                   | The restore end to end on Incus VMs (only on a throwaway machine with KVM)            |

## How a command looks

`crate::ui` (devbox's `devbox_core::ui`) draws the spinners, bars and colour (ARCHITECTURE.md § The terminal); changing how it looks is a change in devbox. To make a new command look right: a row in `Command::activity` (`src/cli.rs`), and a `crate::ui::current().task("…").explain("…")` around each long step inside it (`.expect(Duration)` when you know about how long it takes, `.count(done, total)` when you know how many things). To see it, run the binary on a terminal against a fixture (`MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot`); `MOI_PLAIN=1`, `NO_COLOR=1` or `| cat` show the plain output the tests hold. devbox's `tests/rust/tests/ui.rs` tests the module.

## CI

CI is the shared pipeline ([prabhask5/standards](https://github.com/prabhask5/standards)); the stages are in [`tests/ci.toml`](../tests/ci.toml): `static`, `unit`, `integration`, `build` (both musl targets with `cargo zigbuild`) and `budgets` on every pull request; `restore-e2e` and `systems` on pull requests that touch what they test (and `restore-e2e` on every push to `main`), with the binary `build` made; `restore-e2e-systems`, `whole-e2e`, `readiness` (with the advisory database) and `ssh-client` nightly, and on pull requests that change their own tests. A stage that passes on its retry is reported as flaky. The pre-push hook runs the `[quick]` list; `git push --no-verify` skips it once. Releases are the `[[release]]` in `tests/ci.toml`, on `v*` tags: `scripts/package.sh <target>` and `scripts/verify-release.sh <dir>` are its stages, runnable here (CLAUDE.md, Releases).

## Making a change

Follow CLAUDE.md §4: read the section of ARCHITECTURE.md for the area, write the test first against a fixture server, write any decision you made into ARCHITECTURE.md. The pull request runs every stage.
