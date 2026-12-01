#!/usr/bin/env bash
# Installs the built packages in clean containers of the distributions they are for, and looks at
# what arrived. Needs Docker; run by scripts/verify-release.sh.
#
#   tests/e2e/package-test.sh dist/     (a directory with one amd64 .deb and one x86_64 .rpm)
set -euo pipefail

dist=$(realpath "$1")
deb=$(basename "$(ls "$dist"/*amd64.deb)")
rpm=$(basename "$(ls "$dist"/*x86_64.rpm)")

# inside the container: the files are where the distribution expects them, the unit is not enabled
looks_right='
set -e
moi --version
test -x /usr/bin/moi
test -f /usr/lib/systemd/system/moi.service
grep -q "ExecStart=/usr/bin/moi daemon" /usr/lib/systemd/system/moi.service
test ! -e /etc/systemd/system/multi-user.target.wants/moi.service
test -f /usr/share/bash-completion/completions/moi
test -f /usr/share/fish/vendor_completions.d/moi.fish
moi restore --list | grep -q "^preflight"
moi completions bash | grep -q "_moi()"
'

for image in ubuntu:24.04 ubuntu:26.04 debian:13; do
  echo "=== $deb on $image"
  docker run --rm -v "$dist:/dist:ro" "$image" sh -c "
    set -e
    # container images are set up to drop man pages on installation: look into the package for it
    dpkg -c /dist/$deb | grep -q usr/share/man/man1/moi.1
    dpkg -i /dist/$deb
    $looks_right
    dpkg -r moi
    test ! -e /usr/bin/moi
  "
done
for image in fedora:latest; do
  echo "=== $rpm on $image"
  docker run --rm -v "$dist:/dist:ro" "$image" sh -c "
    set -e
    rpm -qlp /dist/$rpm | grep -q /usr/share/man/man1/moi.1
    # the package is not signed (the release's checksums and attestation vouch for it)
    rpm -i --nodeps --nosignature --define '_pkgverify_level digest' /dist/$rpm
    $looks_right
    rpm -e moi
    test ! -e /usr/bin/moi
  "
done
# the other architecture, emulated: the package installs and the binary runs
arm_deb=$(basename "$(ls "$dist"/*arm64.deb)")
docker run --privileged --rm tonistiigi/binfmt --install arm64 >/dev/null
echo "=== $arm_deb on debian:13 (arm64, emulated)"
docker run --rm --platform linux/arm64 -v "$dist:/dist:ro" debian:13 sh -c "
  set -e
  dpkg -i /dist/$arm_deb
  test \"\$(uname -m)\" = aarch64
  moi --version | grep -q aarch64-unknown-linux-musl
  moi restore --list | grep -q '^preflight'
"
echo "packages: ok"
