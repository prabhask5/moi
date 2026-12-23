# Distribution

One static binary per architecture (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`); every channel repackages the same GitHub Release artifacts. SemVer; breaking means config keys, Kuma message formats, state layout or CLI flags.

**Release procedure** (`[release]` in `tests/ci.toml`, made by the shared pipeline). A release is asked for: `standards release patch|minor|major|pre`, or the *Run workflow* button of CI on GitHub.
- The version comes from the tags and is written into the checkout that is built, never into `main`: the next patch or minor after the last tag, or the version in `Cargo.toml` when that is higher (which is how a major is started). `pre` makes `vX.Y.Z-rc.N`, a pre-release, never the latest and never on crates.io. A tag `vX.Y.Z` pushed by hand is released as it is.
- Every suite runs first, the nightly ones included.
- Each architecture is built on a machine of its own: the static binary, whose `--version` must say the version; `moi-<version>-<target>.tar.gz` (binary, `README.md`, `LICENSE`, `moi.1`, `moi.service`, `completions/`), `.deb` (`cargo deb`) and `.rpm` (`cargo generate-rpm`).
- The files go into a draft with `SHA256SUMS`, attestations (build provenance) and GitHub's generated notes; the crate is published (`CARGO_REGISTRY_TOKEN` in the environment `crates-io`; without it the release says that no crate was); then the draft becomes the release, and its files are downloaded and compared once more. A release that lacks a file the one before had is refused: installers look for them by name. One that fails opens an issue.
- `tests/e2e/packages.sh` (the suite `packages`, on `main`, at night and for a release) installs such files the ways people do: `install-test.sh` (the installer takes a release and refuses a tampered one), `install.sh` with these very files through `MOI_RELEASE_URL=file://…`, `package-test.sh` (the deb on Ubuntu 24.04, 26.04 and Debian 13; the rpm on Fedora and Rocky Linux 10).

**Channels.**
- **Two ways to install are offered to users** (README): the installer and `cargo install cestmoi`. The `.deb`/`.rpm` packages are still built, tested and attached to every release, but the README does not advertise them.
- **Installer**: `curl -fsSL https://get.prabhas.io/moi/install.sh | sh` (the project's host: a Cloudflare Worker, in the `get` repository, that fetches `install.sh` from this repository's `main` on request and keeps no copy, so a change here is live within about 10 minutes of caching and needs no deploy; renaming or moving `install.sh` needs the route changed there. The script itself downloads from the GitHub release), options after `sh -s --`: `--version X.Y.Z`, `--prefix DIR` (default `/usr/local`), `--yes`.
  - Detects the CPU, downloads the tarball and `SHA256SUMS`, and compares the checksum itself rather than with `sha256sum -c` (whose exit status hides a file that is simply not listed): a release that does not list the tarball, or lists another sum, installs nothing.
  - `sudo` is used only when the prefix is not writable as the current user.
  - restic is offered, never installed unasked: `--yes` installs it from the distro, a terminal is asked, anything else gets a note.
  - `MOI_RELEASE_URL` points it at a mirror (and at the tests' own release).
- **`.deb` / `.rpm`**, both named `moi`: `/usr/bin/moi`, `/usr/lib/systemd/system/moi.service` (installed, not enabled), bash/zsh/fish completions, the man page, README and LICENSE. No dependencies (static binary); restic is recommended. Removing the package disables and stops the service first (`packaging/deb/prerm`, `packaging/rpm-preun.sh`). `moi init` enables a packaged unit (when the binary is `/usr/bin/moi`) instead of writing a second one into `/etc`; `moi uninstall` disables it and leaves the file to the package manager.
- **Packages are not signed** (no signing key exists): `SHA256SUMS` and the attestation vouch for them. Fedora refuses unsigned packages by default, so the rpm is installed with `dnf install --nogpgcheck ./moi-*.rpm`. A signed apt/dnf repository, Homebrew (brew does not run as root, and moi is a root service), AUR and Nix are not built.
- **crates.io**: package `cestmoi`, binary `moi` (`cargo install cestmoi`). `tests/fixtures/` and `.github/` are excluded from the crate.

**Generated and committed.** `packaging/moi.service` (the unit `moi init` would write for `/usr/bin/moi`), `packaging/completions/` and `packaging/moi.1` are generated from the code and committed; `tests/suite/packaging.rs` fails when they differ (`MOI_UPDATE_GOLDEN=1 cargo test --test packaging` regenerates). Committed rather than generated at release time because the aarch64 binary cannot run on the build machine. `moi completions <bash|zsh|fish>` prints a script; `moi man` (hidden) prints the page, without the build line so it does not change with every build.

**Version line.** `moi --version` prints `moi X.Y.Z (sha date target)`: `build.rs` takes the sha from `MOI_GIT_SHA` or `GITHUB_SHA` (else `unknown`) and the date from `SOURCE_DATE_EPOCH` when set. No git is needed at build time.

**Schema.** `moi.db` carries its schema version in SQLite's `user_version`: opening applies newer migrations, each in a transaction, and refuses a database newer than the binary knows ("upgrade moi, never downgrade over existing state").

Code: `[release]` in `tests/ci.toml`, `install.sh`, `packaging/`, `build.rs`, `[package.metadata.deb]` and `[package.metadata.generate-rpm]` in `Cargo.toml`, `src/init.rs` (`PACKAGED_UNIT`), `src/state/db.rs`. Tests: `tests/suite/packaging.rs`, `tests/e2e/packages.sh`.
