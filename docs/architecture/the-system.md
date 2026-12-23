# The system

moi is for any Linux server with systemd, and `src/system.rs` is the one place that knows which one it is on. Everything is read from the machine, never from a setting, and every part of moi that depends on the distribution asks this module: no other file looks for `apt-get`, `rpm` or `/var/lib/dpkg`.

**What is read.** `/etc/os-release` (`ID`, `ID_LIKE`, `VERSION_ID`, `PRETTY_NAME`) gives the distribution and its family:

| Family | Package manager | Tested (`Support::Tested`) |
|---|---|---|
| Debian | apt | Debian 13, Ubuntu 24.04 and 26.04 |
| Red Hat | dnf | Fedora, Rocky Linux 10 |
| Arch | pacman | Arch Linux |
| SUSE | zypper | openSUSE Leap |

- Fedora, Arch and Leap are tested "as current": CI pulls the image of the day, so no version is named and every version counts as tested. Debian, Ubuntu and Rocky are tested at the versions named; a point release (`10.3`) is its release.
- Another version of a tested system (Debian 12), or a system built on one (`ID_LIKE`: Linux Mint, AlmaLinux, Manjaro, Tumbleweed), is `Derived`: treated exactly as its family and called "not tested" in one sentence by `doctor`, `init`, the audit and restore's preflight. Nothing is refused for being untested.
- With nothing moi knows in `os-release`, the package manager whose program is there (`apt-get`, `dnf`, `pacman`, `zypper`) says the family, and the system is `Unknown`. With none, moi records no packages, installs nothing, and says so.
- **The kind of machine**, where it changes what moi may do. *Generated* systems — `/run/ostree-booted` (Fedora CoreOS, Silverblue, …), `/etc/NIXOS`, TrueNAS (its name in `os-release`, or its `midclt`), `/etc/unraid-version` — undo or block changes made from outside them: moi installs no packages there (`System::installer` returns the sentence instead) and `moi restore` refuses before it looks at anything, dry run included. *Proxmox VE* (`/etc/pve`, `pveversion`) works, with the advice to use a VM. TrueNAS and Unraid are recognised from their documentation, not from a machine.
- **systemd** is what `sd_booted(3)` asks: the directory `/run/systemd/system`. Without it `moi init` stops with one sentence before discovering anything, and `doctor` calls the service `not here`.

**Package managers.** One trait, `system::packages::PackageManager`, with four implementations (`system/apt.rs`, `dnf.rs`, `pacman.rs`, `zypper.rs`), and only what moi uses:

| What | apt | dnf | pacman | zypper |
|---|---|---|---|---|
| install without questions | `apt-get install -y -q` (after `apt-get update -q`) | `dnf install -y -q` | `pacman -S --noconfirm --needed` | `zypper --non-interactive install` (after `refresh`) |
| installed, and chosen by the user | `dpkg/status` minus apt's `extended_states` | the RPM database minus the dependencies in `libdnf5/packages.toml` (dnf 5) or `history.sqlite` (dnf 4) | `/var/lib/pacman/local/*/desc` (`%REASON%`) | the RPM database minus `/var/lib/zypp/AutoInstalled` |
| held at a version | `hold` in `dpkg/status`; `apt-mark hold` | `versionlock.toml` / `versionlock.list`; `dnf versionlock add` | `IgnorePkg` in `pacman.conf` (comes back with that file) | `/etc/zypp/locks`; `zypper addlock` |
| which names the repositories have | `apt-cache pkgnames` | `dnf repoquery` (not in a dry run) | `pacman -Slq` | `zypper search --match-exact` (not in a dry run) |
| files owned, configuration files with checksums | `dpkg/info/*.list`, `Conffiles` (MD5) | the RPM database | `local/*/files`, `%BACKUP%` (MD5) | the RPM database |
| repositories and keys (restore) | `/etc/apt/sources.list.d`, keyrings, preferences | `/etc/yum.repos.d`, `/etc/pki/rpm-gpg`: only files this machine lacks | `/etc/pacman.conf` | `/etc/zypp/repos.d`: only files this machine lacks |

- **A snapshot leaves no trace**, so reading never runs the package manager. `dnf` writes caches and logs even when only asked something, and so does `zypper`. Even `rpm -qa` touches the `-shm` file of an SQLite RPM database (Fedora, RHEL and theirs), so that database is opened as an immutable file and its rows — package headers in RPM's own layout: an index of (tag, type, offset, count) and a data area — are read in `system/rpm.rs`. Where the RPM database is not SQLite (`ndb` on SUSE) `rpm -qa --qf …` is run: it writes nothing there. `tests/e2e/systems-test.sh` holds every system to this by comparing `/etc`, `/usr` and `/var` before and after a snapshot.
- **A database with changes still in its `-wal` file** cannot be read as an immutable file without missing them. It is copied (with the log) into `<state.dir>/tmp/<random>` and read there, then removed (`packages::with_sqlite`). Without a directory of moi's own it is read as it is on disk.
- **RPM's keys** are stored as packages named `gpg-pubkey`: they are not listed.
- **What the system's installer put there is not the user's choice**: the list of chosen packages leaves out the base install, by the rule of each manager: apt, a package that is `Essential: yes`, `Priority: required` or `important`, or listed in the installer's `/var/log/installer/initial-status.gz`; dnf, one whose reason is not `User`, or that came in the system's first transaction (`INSTALLTID`, tag 1128 of the RPM database); zypper, the same first transaction. *Why:* apt has `bash` and the kernel as not auto-installed, and a restore onto a fresh machine of another release would try to install them by name.
- **apt keeps a package without an architecture of its own** (`Architecture: all`) under the machine's architecture in `extended_states`; matching it by its own architecture would list every such dependency as chosen. The container test compares with `apt-mark showmanual`.
- **pacman is never given `-Sy`.** New package lists without a full upgrade leave a half-upgraded system that may not boot, and moi never upgrades a system: it installs with `-S`, and when that fails says that the lists may be missing or too old and that the upgrade (`pacman -Syu`) is the user's. A package that is in no list — from the AUR, or from a repository whose list was never fetched — is listed by restore, not installed. pacman's keyring (`/etc/pacman.d/gnupg`) holds a private key made on the machine: it is never captured, and a rebuilt machine keeps its own, as it keeps its mirror list.
- **The family's word in a snapshot** (`packages/family`) is `debian`, `rhel` (the Red Hat family's), `arch` or `suse`; the lists of chosen and held packages are `apt-manual.txt` / `apt-hold.txt`, and `dnf-`, `pacman-` and `zypper-` for the other managers.
- **Restore installs from a list only between the same package managers.** Names differ between families, so a server that used apt, rebuilt on Fedora, gets a warning that names the list in the bundle, and the phases that need one tool (`docker-engine`, `incus`, `storage`, pipx) install it under its name here.

**Package names.** `system/names.rs` is one table: for each tool moi needs (`restic`, `smartmontools`, `iptables`, `git`, `curl`, `pipx`, `mdadm`, ZFS, Incus, Docker with compose), its packages on Debian, Ubuntu, Fedora, RHEL and its rebuilds, Arch and SUSE. A cell can be empty, and can name what must be installed first:

| Tool | Debian | Ubuntu | Fedora | Rocky | Arch | Leap |
|---|---|---|---|---|---|---|
| restic | `restic` | `restic` | `restic` | `restic` after `epel-release` | `restic` | `restic` |
| smartctl | `smartmontools` on all |
| iptables | `iptables` | `iptables` | `iptables-nft` | `iptables-nft` | `iptables` | `iptables` |
| git, curl, mdadm | the same name on all |
| pipx | `pipx` | `pipx` | `pipx` | `pipx` after `epel-release` | `python-pipx` | `python313-pipx` |
| ZFS | — (in `contrib`, which is off) | `zfsutils-linux` | — | — | — | — |
| Incus | `incus` | `incus` | `incus` | — | `incus` | — |
| Docker | `docker.io` `docker-compose` | `docker.io` `docker-compose-v2` | `moby-engine` `docker-compose` | — | `docker` `docker-compose` | `docker` `docker-compose` |

The names were read off the real repositories in containers; `tests/e2e/systems-test.sh` installs every cell on every tested system and checks that the program moi looks for arrived (and that `docker compose` answers). A derived system uses the column of what it is built on. An empty cell is said as it is: "… is not installed, and the repositories of Rocky Linux 10 have no package for it".

**Who owns a file.** `PackageManager::owned` gives the files packages own (`Owned`) and each configuration file with the checksum its package shipped. The audit's `config` section and the scripts collector ask it, and a later step will before it offers to remove anything, so the rule is: **when ownership is unknown or in doubt, the file counts as the system's** (`packages::nobodys`).
- *Unknown*: moi can read no package manager here. Nothing is nobody's.
- *Merged `/usr`*: a package may own `/bin/x` where the file is `/usr/bin/x`, or the other way round; Fedora also links `/usr/sbin` to `bin`, Arch `/usr/lib64` to `lib`. `Aliases` reads which of these directories are links on this machine, and both the packages' paths and the path asked about are written through them before they are compared.
- *In doubt*: any other directory on the way to the file that is a link is followed; if it cannot be (a loop, an unreadable link), the file is the system's.
- Two places take the other side on purpose, because there one file too many costs nothing: the scripts index captures a script whose ownership is unknown, and the audit's `state` section lists a directory as application state unless a package is known to own it.
- Generated by the system, never anyone's configuration (so never custom): `/etc/os-release`, the extracted certificate stores (`/etc/ca-certificates/extracted`, `/etc/pki/ca-trust/extracted`), pacman's keyring.

**Parts.** `system/parts.rs` holds one table of what each part of moi needs — a program (by its row in the names table), systemd, virtualization, a package manager, a system that keeps changes — and who says the part is in use (always; the configuration; the Docker socket; devbox's own configuration). `moi doctor`, `moi init`, `moi status`, `moi audit` and restore's preflight all read it, in four words:

| Word | Meaning |
|---|---|
| `works` | in use, and everything it needs is there |
| `off` | the user does not use it |
| `missing` | a program is not installed; the line names its package on this system |
| `not here` | it cannot work on this machine; the line says why |

- `not here` for a reason of the machine (no systemd, no virtualization, a generated system, no package manager) is shown whether the part is used or not. A program no repository has makes a part `not here` only when the part is looked at; otherwise it is `off`.
- **`moi doctor`** prints the system and the table, needs no configuration (so it runs before `moi init`: the parts the user is about to decide on are then looked at as if in use, and none counts as broken), and changes nothing by itself. When a person is at a terminal (`Host::at_terminal`: stdin and stderr are terminals — a pipe that holds a `y` is not a person) it shows the exact commands and asks once whether to run them, for parts in use only; otherwise it prints the commands and the one to run on the server, `moi doctor --fix`. **`--fix`** does at once, at a terminal or not, what loses nothing and needs no decision: it installs what a part in use lacks (using the part was the decision), starts `moi.service` where there is a configuration and it does not run, and gives each file a recent SELinux denial names the label the policy has for it (`restorecon`, which leaves a container's volume alone). What a part not yet in use would need is still asked about, and not done without a terminal. Exit code 1 when a part in use is `missing` or `not here`. `--json`: `{ ok, system, manager, untested, advice, parts: [{key, title, state, why, in_use}], packages: {tool: {packages, first, installed, install} | null}, install }` — `packages` is the whole names table as it reads on this system, which is what the container test installs from.
- **`moi init`** prints the same overview first and makes the same offer (not in a dry run, not with `--yes`). **`moi status`** has one line for each part in use that does not work (`not_working` in `--json`), ending in `moi doctor --fix` where moi can install what it lacks and `moi doctor` where it cannot be here, and after them what devbox's gateway says is wrong (§ devbox). The screen has it among its problems, with the same command. The audit has the same line as a gap.
- **The same sentence everywhere**: `names::not_installed` is what `doctor`, the status line, the audit, restore and the off-site backup's failure say for a missing program ("restic is not installed (package restic, after epel-release)"). The `storage` check keeps its own message for a missing `smartctl`: check messages are a contract (§ Checks).
- **The screen** counts waiting updates through `PackageManager::updates_counted` (a file the system keeps) and `updates_asked` (a command, run by the daily job only): § The screen.
- **CONTEXT.md** has a `Packages` row in its System table with the family's own commands for installing, removing and upgrading, so that an assistant does not suggest `apt` on Fedora; "Installed software" names the manager it lists.

**A unit moi switches off is left as other tools read fine**: `system::switch_off` runs `disable --now`, then `reset-failed` for the unit and, for a timer, its service, so a unit that failed before moi stopped it does not stay a failed unit in Beszel or `systemctl --failed`. The cleanup, the login screen (motd-news), Beszel, the tunnel and a rival DNS updater use it.
