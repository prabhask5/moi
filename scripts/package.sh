#!/usr/bin/env bash
# Builds and packages one release target into dist/: the static binary, a tarball
# moi-<version>-<target>.tar.gz (binary, README.md, LICENSE, moi.1, moi.service, completions/),
# a .deb (cargo deb) and an .rpm (cargo generate-rpm). ARCHITECTURE.md § Distribution.
#   scripts/package.sh x86_64-unknown-linux-musl
# Needs zig, cargo-zigbuild, cargo-deb and cargo-generate-rpm.
set -euo pipefail
cd "$(dirname "$0")/.."

target=${1:?usage: scripts/package.sh <target>}
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

MOI_GIT_SHA=${MOI_GIT_SHA:-${GITHUB_SHA:-$(git rev-parse HEAD)}} cargo zigbuild --release --locked --target "$target"

d=moi-$v-$target
rm -rf "dist/$d" && mkdir -p "dist/$d"
cp "target/$target/release/moi" README.md LICENSE packaging/moi.1 packaging/moi.service "dist/$d/"
cp -r packaging/completions "dist/$d/"
tar -C dist -czf "dist/$d.tar.gz" "$d"
rm -rf "dist/$d"

cargo deb --no-build --no-strip --target "$target" --output dist/
cargo generate-rpm --target "$target" --output dist/
ls -l dist
