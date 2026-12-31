# Development

How to build moi, try it and change it. How each area works and why is in [ARCHITECTURE.md](../ARCHITECTURE.md); the rules, and how a change gets in, in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Setup

You need Rust (`rust-toolchain.toml` picks the version by itself; the oldest that works is `rust-version` in `Cargo.toml`), a C compiler, and Python 3 for the stand-ins some tests start. macOS and Linux both work.

```bash
git clone https://github.com/prabhask5/moi && cd moi
cargo test                            # every test that needs nothing else: about five minutes the first time
```

`cargo test` lists some tests as ignored: they talk to real services in Docker, and CI runs them (`standards run integration` below).

## Try it on an invented server

**Never run moi, its tests or its scripts against the real system of the machine you are on.** Every access to the machine goes through `host::Host`, and with `MOI_ROOT` it is given an invented server instead: `atlas`, a homelab with everything on it, or one of the others in `tests/fixtures/hosts/`. What moi writes goes to `MOI_ROOT_OVERLAY`, and nothing of it reaches your computer.

```bash
export MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-atlas
cargo run                             # the screen
cargo run -- snapshot
cargo run -- audit
```

**The app in your browser.** It is off until the configuration turns it on, so give atlas one that does:

```bash
mkdir -p /tmp/moi-atlas/etc/moi
cp tests/fixtures/hosts/atlas/root/etc/moi/moi.toml /tmp/moi-atlas/etc/moi/
printf '\n[app]\nenabled = true\nhostname = "moi.example.com"\ndemo = true\n' >> /tmp/moi-atlas/etc/moi/moi.toml
cargo run -- app serve --listen 127.0.0.1:8080 --here http://localhost:8080
```

<http://localhost:8080/demo> is the whole app with invented data and any passcode. For the app itself on atlas, `cargo run -- app passcode` in a second terminal (with the same two variables) prints a link to choose a passcode: open its path under `http://localhost:8080`. The app's files are plain JavaScript and CSS in `src/web/`, built into the binary, so start it again after a change; there is no build step for them.

**The app's tests** drive it in a browser:

```bash
cargo build && cd tests/pages
npm ci && npx playwright install chromium
npx playwright test app.spec.ts --project=phone
```

## Commands

| Command                                           | What it does                                                                          |
| ------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `cargo test --test suite <area>::<test>`          | One test, or an area's (`app::`, `backup::`)                                         |
| `MOI_UPDATE_GOLDEN=1 cargo test --test <name>`    | Rewrite the golden files a test compares with; review the diff                        |
| `python3 scripts/icons.py`                       | Make every icon of moi's app from its two drawings (needs Pillow)                      |
| `git config core.hooksPath .githooks`             | Run the quick checks before every push, where `standards` is installed               |
| `standards check`                                 | What CI would run for your change: the tests it can affect, format, clippy, hygiene, links (`--all` for everything). `standards` is the shared pipeline's command ([how to get it](https://github.com/prabhask5/standards#on-your-computer)) |
| `standards suites`, `standards run <suite> [<test>]` | The suites of CI; one of them, exactly as CI runs it |
| `cargo fmt --all` / `cargo clippy --all-targets --all-features -- -D warnings` | Formatting and lints                            |
| `cargo deny check`                                | Licenses, advisories, sources (`deny.toml`); CI checks advisories nightly             |
| `standards run budgets`                           | The release build against `budgets.toml`                                              |
| `standards run integration`                       | The integration tests: starts (`tests/it/services.sh up`) and afterwards removes real Uptime Kuma 1.23 and 2.x, Postgres, an S3 server, Traefik 3 and Nginx Proxy Manager, AdGuard Home beside a DHCP server, Pebble with the pinned lego and two of Beszel's hubs (`tests/it/services.sh env` prints the variables the tests read and the knobs that point moi's certificate at Pebble: `MOI_LEGO`, `MOI_ACME_SERVER`, `MOI_ACME_CA`, `MOI_ACME_RESOLVERS`, `MOI_ACME_WAIT`, `MOI_EXE`, `MOI_CF_API_URL`; `systemd-socket-activate` must be there for `tests/beszel_it.rs`; `proxies` instead of `up` starts only the two proxies and their web server, for `tests/proxy_it.rs`) |
| `standards run restore`                           | The restore end to end on Incus VMs (only on a throwaway machine with KVM)            |

## How a command looks

`crate::ui` (devbox's `devbox_core::ui`) draws the spinners, bars and colour (ARCHITECTURE.md § The terminal); changing how it looks is a change in devbox. To make a new command look right: a row in `Command::activity` (`src/cli.rs`), and a `crate::ui::current().task("…").explain("…")` around each long step inside it (`.expect(Duration)` when you know about how long it takes, `.count(done, total)` when you know how many things). To see it, run the binary on a terminal against a fixture (`MOI_ROOT=tests/fixtures/hosts/atlas MOI_ROOT_OVERLAY=/tmp/moi-overlay cargo run -- snapshot`); `MOI_PLAIN=1`, `NO_COLOR=1` or `| cat` show the plain output the tests hold. devbox's `tests/rust/tests/ui.rs` tests the module.

## CI

CI is the shared pipeline ([prabhask5/standards](https://github.com/prabhask5/standards)): it finds the tests, linters and checks by itself, and [`tests/ci.toml`](../tests/ci.toml) names the suites that need real programs or machines and the release. Which of them run when, and why, is ARCHITECTURE.md § CI. After a push, `standards wait` says what failed, with the reason and the command that runs it alone. Releases: CONTRIBUTING.md § 5.

## Making a change

Follow CONTRIBUTING.md § 4: read the section of ARCHITECTURE.md for the area, write the test first against a fixture server, write any decision you made into ARCHITECTURE.md. A pull request merges when `ci / required` is green.
