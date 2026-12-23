#!/usr/bin/env bash
# The files of a release, installed the ways people install them (ARCHITECTURE.md § Distribution):
# install.sh takes what the checksums vouch for and nothing else, then these very files, and the
# packages install on the distributions they are for. `standards run packages` makes the files.
#
#   tests/e2e/packages.sh dist/
set -euo pipefail

dist=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

tarball=$(basename "$(ls "$dist"/moi-*-unknown-linux-musl.tar.gz)")
version=${tarball#moi-}
version=${version%-*-unknown-linux-musl.tar.gz}
mkdir "$work/bin"
tar -xzf "$dist/$tarball" -C "$work/bin" --strip-components 1
for file in moi README.md LICENSE moi.1 moi.service completions/moi.bash completions/_moi completions/moi.fish; do
  test -e "$work/bin/$file" || { echo "the tarball has no $file" >&2; exit 1; }
done
"$here/install-test.sh" "$work/bin/moi"

echo "--- the installer installs these files"
MOI_RELEASE_URL="file://$dist" sh "$here/../../install.sh" --version "$version" --prefix "$work/prefix"
"$work/prefix/bin/moi" --version

"$here/package-test.sh" "$dist"
