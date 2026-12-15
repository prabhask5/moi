#!/usr/bin/env bash
# moi on the real systems it is tested on, each in a container of its image. For one system
# (ARCHITECTURE.md § The system):
#   - `moi doctor` knows it and calls it tested;
#   - every package of the names table installs with the exact commands moi would run, and brings the
#     program moi looks for;
#   - a snapshot records the packages the owner chose and the ones held as the package manager itself
#     lists them, and changes nothing in /etc, /usr or /var outside moi's state directory;
#   - the audit finds the file the owner wrote and the configuration file they changed, and calls no
#     file custom that the package manager says a package owns.
#
#   tests/e2e/systems-test.sh <static moi binary> <system>...
#   systems: debian-13 ubuntu-24.04 ubuntu-26.04 fedora rocky-10 arch opensuse-leap
#
# Needs Docker and python3. Nothing of this runs on the machine itself.
set -euo pipefail
moi=$(realpath "$1")
shift
declare -A IMAGE=([debian-13]=debian:13 [ubuntu-24.04]=ubuntu:24.04 [ubuntu-26.04]=ubuntu:26.04 [fedora]=fedora:latest
  [rocky-10]=rockylinux/rockylinux:10 [arch]=archlinux:latest [opensuse-leap]=opensuse/leap:latest)
work=$(mktemp -d)
box=""
cleanup() { if [[ -n $box ]]; then docker rm -f "$box" >/dev/null 2>&1 || true; fi; rm -rf "$work"; }
trap cleanup EXIT
in_box() { docker exec "$box" sh -c "$1" </dev/null; }
fail() { echo "FAILED ($system): $*" >&2; exit 1; }

# What the owner of each kind of system does, in the package manager's own words.
setup() {  # make the package lists current, as the owner of a new machine has
  case $1 in apt) echo 'apt-get update -qq' ;; pacman) echo 'pacman -Syu --noconfirm >/dev/null' ;; *) echo true ;; esac
}
hold() {
  case $1 in
    apt) echo 'apt-mark hold bash >/dev/null' ;;
    dnf) echo '(dnf versionlock --help >/dev/null 2>&1 || dnf install -y -q python3-dnf-plugin-versionlock >/dev/null) && dnf versionlock add -q bash >/dev/null' ;;
    pacman) echo "sed -i 's/^#IgnorePkg.*/IgnorePkg = bash/' /etc/pacman.conf" ;;
    zypper) echo 'zypper --non-interactive --quiet addlock bash >/dev/null' ;;
  esac
}
chosen() {  # the packages the owner chose, as the package manager lists them
  case $1 in
    apt) echo 'apt-mark showmanual' ;;
    dnf) echo "dnf -q repoquery --userinstalled --qf '%{name}\n'" ;;
    pacman) echo 'pacman -Qqe' ;;
    zypper) echo "zypper --non-interactive --quiet packages --userinstalled | awk -F'|' 'NR>2 {gsub(/ /, \"\", \$3); print \$3}'" ;;
  esac
}
base() {  # the system's base install, which moi leaves out of what the owner chose (src/system/apt.rs, rpm.rs)
  case $1 in
    apt) echo "dpkg-query -W -f='\${Package}|\${Essential}|\${Priority}\n' | awk -F'|' '\$2==\"yes\" || \$3==\"required\" || \$3==\"important\" {print \$1}'; [ -f /var/log/installer/initial-status.gz ] && zcat /var/log/installer/initial-status.gz | sed -n 's/^Package: //p'; true" ;;
    dnf|zypper) echo "rpm -qa --qf '%{INSTALLTID} %{NAME}\n' | awk '\$1 != 0 {print}' | sort -n | awk 'NR==1 {first=\$1} \$1==first {print \$2}'" ;;
    pacman) echo 'true' ;;
  esac
}
config_of() {  # a configuration file smartmontools ships
  case $1 in
    apt) echo "dpkg-query -W -f='\${Conffiles}\n' smartmontools | awk 'NF {print \$1; exit}'" ;;
    pacman) echo "pacman -Qii smartmontools | sed -n 's/^Backup Files *: *//p' | awk '{print \$1; exit}'" ;;
    *) echo 'rpm -qc smartmontools | head -n 1' ;;
  esac
}
owner_of() {  # succeeds when a package owns the path
  case $1 in apt) echo 'dpkg -S' ;; pacman) echo 'pacman -Qo' ;; *) echo 'rpm -qf' ;; esac
}

for system in "$@"; do
  image=${IMAGE[$system]:?unknown system $system}
  echo "=== $system ($image)"
  box="moi-systems-$system"
  docker rm -f "$box" >/dev/null 2>&1 || true
  docker run -d --name "$box" -v "$moi:/usr/local/bin/moi:ro" "$image" sleep 3600 >/dev/null

  # ---- doctor knows the system
  # (exit code 1: a container runs no systemd, so the service is a part that does not work here)
  in_box 'moi doctor --json || [ $? -eq 1 ]' > "$work/doctor.json"
  manager=$(python3 -c 'import json, sys; d = json.load(open(sys.argv[1])); s = d["system"]
assert s["support"] == "tested", s
assert s["kind"] == "ordinary", s
print(d["manager"])' "$work/doctor.json")
  echo "  $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["system"]["name"])' "$work/doctor.json"): tested, $manager"
  in_box "$(setup "$manager")"

  # ---- every package of the names table installs, with the commands moi shows
  python3 -c 'import json, sys
for tool, cell in sorted(json.load(open(sys.argv[1]))["packages"].items()):
    print(tool, "-" if cell is None else " && ".join(cell["install"]), sep="\t")' "$work/doctor.json" > "$work/table"
  while IFS=$'\t' read -r tool commands; do
    if [[ $commands == - ]]; then echo "  $tool: no package on this system"; continue; fi
    echo "  $tool: $commands"
    in_box "$commands" > "$work/install.log" 2>&1 || { tail -n 30 "$work/install.log"; fail "installing $tool"; }
  done < "$work/table"
  in_box 'moi doctor --json || [ $? -eq 1 ]' > "$work/after.json"
  python3 -c 'import json, sys
missing = [tool for tool, cell in json.load(open(sys.argv[1]))["packages"].items() if cell and not cell["installed"]]
assert not missing, f"installed, and the program is not there: {missing}"' "$work/after.json"
  if grep -q '^docker	[^-]' "$work/table"; then
    in_box 'docker compose version >/dev/null' || fail "the Docker package brings no \`docker compose\`"
  fi

  # ---- what an owner leaves behind
  in_box "$(hold "$manager")"
  conf=$(in_box "$(config_of "$manager")")
  [[ -n $conf ]] || fail "smartmontools ships no configuration file here"
  in_box "echo '# changed by the owner' >> $conf && echo 'mine = true' > /etc/moi-systems-test.conf && mkdir -p /etc/moi && : > /etc/moi/moi.toml"

  # ---- a snapshot: what the owner chose, what is held, and no trace
  in_box 'touch /tmp/stamp && sleep 1 && moi snapshot --quiet >/dev/null 2>&1'
  # nothing of the system's changed: not the package manager's databases, caches, logs or locks (moi's
  # own state directory is new, and so /var/lib lists one more entry)
  in_box 'find /etc /usr /var -xdev -newer /tmp/stamp -not -path /var/lib -not -path /var/lib/moi -not -path "/var/lib/moi/*"' > "$work/trace"
  [[ ! -s $work/trace ]] || { cat "$work/trace"; fail "the snapshot left a trace in the system outside /var/lib/moi"; }
  in_box "cat /var/lib/moi/state/snapshot/packages/*-manual.txt" | sort -u > "$work/mine"
  in_box "$(base "$manager")" | sed '/^$/d' | sort -u > "$work/base"
  in_box "$(chosen "$manager")" | sed '/^$/d' | sort -u | comm -23 - "$work/base" > "$work/theirs"
  diff "$work/theirs" "$work/mine" > "$work/diff" || { cat "$work/diff"; fail "the packages the owner chose are not the ones $manager lists, without the base install (< $manager, > moi)"; }
  echo "  chosen by the owner: $(wc -l < "$work/mine") packages, as $manager lists them"
  [[ $(in_box "cat /var/lib/moi/state/snapshot/packages/*-hold.txt") == bash ]] || fail "the held package is not recorded"

  # ---- the audit: who owns what (on a server that was not installed today: the audit takes files as
  # old as the installation for the installer's)
  in_box 'touch -d 2026-01-01 /etc/machine-id'
  in_box 'moi audit --quiet >/dev/null; cat /var/lib/moi/state/audit.md' > "$work/audit.md"
  grep -q 'ownership is unknown' "$work/audit.md" && fail "ownership is not known"
  grep -qx '/etc/moi-systems-test.conf' "$work/audit.md" || fail "the owner's file is not called custom"
  grep -qF "\`$conf\` differs from the version its package ships" "$work/audit.md" || fail "the changed $conf was not found"
  # every file moi calls custom: the package manager must agree that no package owns it
  awk '/custom file\(s\) in \/etc that no package owns/ {found = 1; next} found && /^```$/ {if (++fences == 2) exit; next} found && fences == 1' "$work/audit.md" > "$work/custom"
  while read -r path; do
    if in_box "$(owner_of "$manager") '$path' >/dev/null 2>&1"; then fail "$path is called custom, and $manager says a package owns it"; fi
  done < "$work/custom"
  echo "  custom files in /etc: $(wc -l < "$work/custom"), none of them a package's; $conf found changed"

  docker rm -f "$box" >/dev/null
  box=""
done
echo "ok"
