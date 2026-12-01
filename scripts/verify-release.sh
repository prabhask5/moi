#!/usr/bin/env bash
# Checks the files of a release before it is published: the crate packages for crates.io,
# SHA256SUMS, the installer installs a release and refuses a tampered one, install.sh installs
# these very files, and the packages install on Ubuntu, Debian and Fedora. ARCHITECTURE.md § Distribution.
#   scripts/verify-release.sh <directory with the files of scripts/package.sh for both targets>
# Needs Docker (tests/e2e/package-test.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

dist=$(cd "${1:?usage: scripts/verify-release.sh <directory>}" && pwd)
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# First, while the checkout is clean: cargo refuses to package a tree with stray files.
cargo package --locked --no-verify && cargo package --locked --list | grep -c .

(cd "$dist" && rm -f SHA256SUMS && sha256sum -- * > SHA256SUMS && cat SHA256SUMS)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin" && tar -xzf "$dist"/moi-*-x86_64-unknown-linux-musl.tar.gz -C "$work/bin" --strip-components 1
"$work/bin/moi" --version
tests/e2e/install-test.sh "$work/bin/moi"

MOI_RELEASE_URL="file://$dist" sh install.sh --version "$v" --prefix "$work/prefix"
"$work/prefix/bin/moi" --version

tests/e2e/package-test.sh "$dist"
