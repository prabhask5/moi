#!/usr/bin/env bash
# Record the fixture servers of the systems moi is tested on from their container images:
#   tests/fixtures/record.sh [fedora|rocky|arch|opensuse]...     (none named: all four)
#
# A container is not a server, so each one is first given what an owner leaves behind: a file of their
# own in /etc, a package's configuration file changed, a package held, and (where installing needs no
# upgrade) a package of their own choice. Then what moi reads is copied out, cut down to the packages
# that own little: the package manager's records, the files those packages own in /etc, os-release.
# What a container lacks is added by hand: a hostname, the marker that systemd runs, stand-ins for the
# programs moi looks for. tests/fixtures/README.md says what each fixture holds.
#
# Needs Docker and python3. The images move, so a new recording changes package versions: review the
# diff, then regenerate the goldens (MOI_UPDATE_GOLDEN=1, one test of tests/suite/systems.rs at a time).
set -euo pipefail
cd "$(dirname "$0")"
declare -A IMAGE=([fedora]=fedora:latest [rocky]=rockylinux/rockylinux:10 [arch]=archlinux:latest [opensuse]=opensuse/leap:latest)
# Packages kept whatever their size: the shell, the package manager, and where its header is small the
# layout of the filesystem (on Fedora and Rocky that one header is over a megabyte).
declare -A KEEP=([fedora]="bash setup dnf5 fedora-repos" [rocky]="bash setup dnf rocky-repos python3-dnf-plugin-versionlock"
  [arch]="base bash filesystem pacman pacman-mirrorlist" [opensuse]="bash filesystem libzypp zypper openSUSE-repos-Leap")

# Runs in the container: leaves /out/root (files as they are on the system) and /out/packages (names kept).
inside() {
  cat <<'INSIDE'
set -eu
keep="$1"
mkdir -p /out/root/etc
copy() { for f in "$@"; do if [ -e "$f" ] || [ -L "$f" ]; then mkdir -p "/out/root$(dirname "$f")"; cp -a "$f" "/out/root$f"; fi; done; }
# a package is kept if it is named, or owns something in /etc and at most 130 files
small() { n=$(printf '%s\n' "$1" | grep -c . || true); e=$(printf '%s\n' "$1" | grep -c '^/etc/' || true); [ "$e" -gt 0 ] && [ "$n" -le 130 ]; }
named() { case " $keep " in *" $1 "*) return 0 ;; esac; return 1; }

# ---- what an owner leaves behind
printf '# written by the owner of this server\nlisten = 127.0.0.1:8080\n' > /etc/myapp.conf
if command -v dnf >/dev/null; then
  dnf install -y -q tree >/dev/null
  if ! dnf versionlock --help >/dev/null 2>&1; then dnf install -y -q python3-dnf-plugin-versionlock >/dev/null; fi
  dnf versionlock add -q bash >/dev/null
  echo '# the owner: keep three kernels' >> /etc/dnf/dnf.conf
elif command -v zypper >/dev/null; then
  zypper --non-interactive --quiet install tree >/dev/null
  zypper --non-interactive --quiet addlock bash >/dev/null
  echo '# the owner: this one needs no reboot' >> /etc/zypp/needreboot
elif command -v pacman >/dev/null; then
  # nothing is installed here: that would take an upgrade of the whole system first
  sed -i 's/^#IgnorePkg.*/IgnorePkg = bash/' /etc/pacman.conf
  echo '# the owner: build with eight jobs' >> /etc/makepkg.conf
fi

# ---- the package manager's records, cut down
if command -v rpm >/dev/null; then
  for p in $(rpm -qa --qf '%{NAME}\n' | sort -u); do
    files=$(rpm -ql "$p" 2>/dev/null || true)
    if named "$p" || [ "$p" = tree ] || small "$files"; then echo "$p" >> /out/packages; printf '%s\n' "$files" | grep '^/etc/' >> /out/owned || true; fi
  done
  db=$(rpm -E '%{_dbpath}')
  if [ -e "$db/rpmdb.sqlite" ]; then
    mkdir -p /out/db && cp "$db"/rpmdb.sqlite* /out/db/ && echo "$db" > /out/db/path
  else
    # not an SQLite database: what `rpm` answers moi's two questions, for the kept packages
    mkdir -p "/out/root$db" && : > "/out/root$db/Packages.db"
    for p in $(cat /out/packages); do
      rpm -q --qf '%{NAME}\t%|EPOCH?{%{EPOCH}:}|%{VERSION}-%{RELEASE}\t%{INSTALLTID}\n' "$p" >> /out/rpm-packages
      rpm -q --qf '[%{FILENAMES}\t%{FILEFLAGS}\t%{FILEDIGESTS}\t%{=FILEDIGESTALGO}\n]' "$p" >> /out/rpm-files
    done
  fi
  mkdir -p /out/dnf && cp /var/lib/dnf/history.sqlite* /out/dnf/ 2>/dev/null || true
  copy /usr/lib/sysimage/libdnf5/packages.toml /var/lib/zypp/AutoInstalled
else
  for d in /var/lib/pacman/local/*/; do
    p=$(sed -n '/^%NAME%$/{n;p;}' "$d/desc")
    files=$(sed -n '/^%FILES%$/,/^$/p' "$d/files" | sed '1d;/^$/d;s|^|/|')
    if named "$p" || small "$files"; then echo "$p" >> /out/packages; printf '%s\n' "$files" | grep '^/etc/' >> /out/owned || true; copy "$d/desc" "$d/files"; fi
  done
  copy /var/lib/pacman/local/ALPM_DB_VERSION
fi

# ---- the files: what the kept packages own in /etc, what the owner left, what says which system this is
# (not what Docker writes into a container, nor the password files: they say nothing about the system)
grep -vxE '/etc/(resolv\.conf|hosts|hostname|mtab|shadow|gshadow)' /out/owned > /out/wanted
# A file over 16 KB (/etc/services, mime.types) is left out, a repository's key excepted: no test reads
# one, and the fixture stays small.
while read -r f; do
  if [ -d "$f" ] && [ ! -L "$f" ]; then mkdir -p "/out/root$f"
  elif [ -L "$f" ] || [ "${f#/etc/pki/rpm-gpg/}" != "$f" ] || [ "$(wc -c < "$f" 2>/dev/null || echo 0)" -le 16384 ]; then copy "$f"; fi
done < /out/wanted
copy /etc/myapp.conf /etc/passwd /etc/group /etc/os-release /usr/lib/os-release /etc/dnf/versionlock.toml /etc/dnf/plugins/versionlock.list \
  /etc/zypp/locks /etc/yum.repos.d /etc/zypp/repos.d /etc/pacman.conf /etc/makepkg.conf /bin /sbin /lib /lib64 /usr/sbin /usr/lib64
# links to directories are kept as links; the directories themselves are not copied
for l in /bin /sbin /lib /lib64 /usr/sbin /usr/lib64; do [ -L "$l" ] || rm -rf "/out/root$l"; done
chmod -R a+rwX /out
INSIDE
}

record() {
  local name=$1 image=${IMAGE[$1]} host=hosts/$1 out
  out=$(mktemp -d)
  echo "recording $name from $image"
  inside | docker run --rm -i -v "$out:/out" "$image" sh -s "${KEEP[$name]}" >/dev/null
  rm -rf "$host" && mkdir -p "$host"
  cp -a "$out/root" "$host/root"
  python3 - "$out" "$host" "$name" <<'PY'
import os, sqlite3, sys
out, host, name = sys.argv[1:]
root = os.path.join(host, "root")
kept = set(open(os.path.join(out, "packages")).read().split())

def key(line):  # FixtureHost::command_key: 64-bit FNV-1a of the command line
    h = 0xcbf29ce484222325
    for b in line.encode():
        h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"

def write(path, data, mode="w"):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, mode) as f:
        f.write(data)

# the RPM database: the kept packages' headers, in a table laid out as rpm's own
db = os.path.join(out, "db", "rpmdb.sqlite")
if os.path.exists(db):
    where = open(os.path.join(out, "db", "path")).read().strip()
    src = sqlite3.connect(db)
    target = os.path.join(root, where.lstrip("/"), "rpmdb.sqlite")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    dst = sqlite3.connect(target)
    dst.execute("CREATE TABLE Packages (hnum INTEGER PRIMARY KEY AUTOINCREMENT, blob BLOB NOT NULL)")
    rows = src.execute("SELECT DISTINCT p.hnum, p.blob FROM Packages p JOIN Name n ON n.hnum = p.hnum WHERE n.key IN (%s) ORDER BY p.hnum"
                       % ",".join("?" * len(kept)), sorted(kept)).fetchall()
    dst.executemany("INSERT INTO Packages VALUES (?, ?)", rows)
    dst.commit(); dst.close()
# dnf 4's history, with what was still in its write-ahead log written into it
history = os.path.join(out, "dnf", "history.sqlite")
if os.path.exists(history):
    target = os.path.join(root, "var/lib/dnf/history.sqlite")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    sqlite3.connect(history).execute("VACUUM INTO ?", (target,))
# rpm's answers where the database is not an SQLite file
for file, fmt in (("rpm-packages", r"%{NAME}\t%|EPOCH?{%{EPOCH}:}|%{VERSION}-%{RELEASE}\t%{INSTALLTID}\n"),
                  ("rpm-files", r"[%{FILENAMES}\t%{FILEFLAGS}\t%{FILEDIGESTS}\t%{=FILEDIGESTALGO}\n]")):
    path = os.path.join(out, file)
    if os.path.exists(path):
        line = f"rpm -qa --qf {fmt}"
        write(os.path.join(host, "commands", key(line) + ".cmd"), line + "\n")
        write(os.path.join(host, "commands", key(line) + ".out"), open(path).read())
# the audit measures /var/lib: nothing of any size is there
line = "nice -n 19 ionice -c3 du -x -B1 -d 2 /var/lib"
write(os.path.join(host, "commands", key(line) + ".cmd"), line + "\n")
write(os.path.join(host, "commands", key(line) + ".out"), "4096\t/var/lib\n")
# what a container does not have
write(os.path.join(root, "proc/sys/kernel/hostname"), name + "\n")
write(os.path.join(root, "proc/sys/kernel/arch"), "x86_64\n")
write(os.path.join(root, "run/systemd/system/.gitkeep"), "")
write(os.path.join(root, "etc/moi/moi.toml"), "")
manager = {"fedora": "dnf", "rocky": "dnf", "arch": "pacman", "opensuse": "zypper"}[name]
for program in {manager, "rpm" if manager != "pacman" else manager, "systemctl"}:
    write(os.path.join(root, "usr/bin", program), "")
write(os.path.join(host, "clock"), "2026-12-09T12:00:00Z\n")
PY
  # git keeps no empty directory, and the host does not see a .gitkeep
  find "$host/root" -type d -empty -exec touch {}/.gitkeep \;
  rm -rf "$out"
  du -sh "$host" | sed 's/^/  /'
}

for name in "${@:-fedora rocky arch opensuse}"; do for one in $name; do record "$one"; done; done
