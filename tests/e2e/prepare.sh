#!/usr/bin/env bash
# First in every end-to-end VM: says what is running, and makes the image the machine its
# distribution's installer leaves — nothing is switched off, and what an installed system has on is
# on. An image built for containers and VMs may come without firewalld or with SELinux not enforcing;
# a Fedora, Rocky or openSUSE server has both. Exit code 100 asks tests/e2e/run.sh for a reboot and
# another run of this script. Runs as root inside a throwaway VM.
set -euxo pipefail
# shellcheck source=tests/e2e/lib.sh
. /root/lib.sh
versions

again=0
case $manager in
  apt) thrice apt-get update -q ;;
  zypper)
    # The image's repositories name one CDN (cdn.opensuse.org), which was unreachable for minutes
    # (`Curl error (22)`, 2026-12-17, all tries). libzypp takes the first baseurl of a repository
    # that answers, so openSUSE's mirror redirector is given as a second.
    for repo in /etc/zypp/repos.d/*.repo; do
      grep -q '^baseurl=http://cdn.opensuse.org/' "$repo" || continue
      grep -q '^baseurl=https://download.opensuse.org/' "$repo" && continue
      sed -n 's|^baseurl=http://cdn.opensuse.org/|baseurl=https://download.opensuse.org/|p' "$repo" >> "$repo"
    done
    thrice zypper --non-interactive refresh ;;
  pacman)
    # the image lists one mirror (mirrors.kernel.org), and every retry met the same timeout: several,
    # in other places, and pacman takes the next where one fails
    cat > /etc/pacman.d/mirrorlist <<'MIRRORS'
Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch
Server = https://mirror.rackspace.com/archlinux/$repo/os/$arch
Server = https://ftp.fau.de/archlinux/$repo/os/$arch
Server = https://mirrors.kernel.org/archlinux/$repo/os/$arch
MIRRORS
    # a rolling system is brought up to date as a whole before anything is installed (never
    # `pacman -Sy <package>`); a new kernel needs a boot before its modules can be loaded
    if [ ! -e /root/.updated ]; then
      # The image names one mirror (mirrors.kernel.org), and when it was slow or did not answer all
      # three tries failed (8 runs, 2026-12-12 to 12-16). pacman goes down its list file by file, so
      # two of Arch's own worldwide mirrors come first and the image's stays as the last.
      { printf 'Server = https://%s/$repo/os/$arch\n' geo.mirror.pkgbuild.com fastly.mirror.pkgbuild.com
        grep '^Server' /etc/pacman.d/mirrorlist || true; } > /root/mirrorlist
      mv /root/mirrorlist /etc/pacman.d/mirrorlist
      thrice pacman -Syu --noconfirm
      touch /root/.updated
      [ -d "/usr/lib/modules/$(uname -r)" ] || again=1
    fi
    ;;
esac
# what the test itself uses, and what every server has: sshd, and a way to copy files to it
case $manager in
  apt) native openssh-server openssh-client rsync curl python3 ;;
  dnf) native openssh-server openssh-clients rsync curl python3 tar ;;
  pacman) native openssh rsync curl python tar ;;
  zypper) native openssh rsync curl python3 tar ;;
esac

case "$ID" in
  fedora | rocky | opensuse*)
    # the firewall of an installed system
    command -v firewall-cmd >/dev/null 2>&1 || native firewalld
    systemctl enable --now firewalld
    firewall-cmd --state
    # SELinux, enforcing with the distribution's own policy. Where the image comes without it, it is
    # turned on the way its documentation says: permissive for the boot that labels the disk, then
    # enforcing while the machine runs, then a boot that has to come up enforcing.
    not_proven() {
      cat /proc/cmdline; cat /etc/selinux/config || true
      cat /root/agent-denials.txt 2>/dev/null || true
      if [ "$manager" = zypper ]; then
        # the image of openSUSE comes without SELinux; an installed Leap has it. Said, not hidden:
        # the run goes on and its last line says that SELinux was not on
        echo "NOT PROVEN: SELinux could not be turned on in this image of $PRETTY_NAME"
        sed -i 's/^SELINUX=.*/SELINUX=permissive/' /etc/selinux/config || true
        touch /root/.selinux-not-here
      else
        echo "SELinux is not enforcing on this machine after it was turned on" >&2
        exit 1
      fi
    }
    if [ -e /root/.selinux-not-here ]; then
      :
    elif [ "$(selinux_here)" = enforcing ]; then
      if [ -e /root/.selinux-tried ] && [ ! -e /root/.selinux-booted ]; then
        touch /root/.selinux-booted
        again=1
      fi
    elif [ -e /root/.selinux-tried ]; then
      not_proven
    elif [ -e /root/.selinux-asked ]; then
      if [ ! -e /sys/fs/selinux/enforce ]; then
        not_proven
      else
        for _ in $(seq 60); do [ -e /.autorelabel ] || break; sleep 5; done
        # an image without the service that labels the disk at boot (openSUSE's): labelled here
        ls -Z /usr/bin/bash /etc/passwd || true
        label=$(stat -c %C /usr/bin/bash)
        if [[ $label != *:object_r:*_t* || $label == *unlabeled_t* ]]; then
          restorecon -RF -e /proc -e /sys -e /dev -e /run / > /dev/null 2>&1 || true
          ls -Z /usr/bin/bash /etc/passwd || true
        fi
        # what the policy would have refused during this boot, for whoever reads a red night
        (ausearch -m avc -ts boot 2>/dev/null || journalctl -k -b --no-pager | grep -i 'avc:') | tail -n 40 || true
        # The way into this VM is Incus's agent, which the image starts from a disk without labels:
        # a confined init may not run a program from there. It runs from a copy that has the label
        # programs have, as a package would give it; nothing of SELinux is loosened.
        mkdir -p /etc/systemd/system/incus-agent.service.d
        cat > /etc/systemd/system/incus-agent.service.d/labelled.conf <<'UNIT'
[Service]
ExecStartPre=/bin/sh -c 'install -m 0700 /run/incus_agent/incus-agent /usr/local/sbin/incus-agent && restorecon /usr/local/sbin/incus-agent'
ExecStart=
ExecStart=/usr/local/sbin/incus-agent
UNIT
        restorecon -v /usr/lib/systemd/incus-agent-setup /etc/systemd/system/incus-agent.service.d/labelled.conf || true
        systemctl daemon-reload
        sed -i 's/^SELINUX=.*/SELINUX=enforcing/' /etc/selinux/config
        # enforcing now, and the agent started again under it; if it does not start, back to
        # permissive with the refusals written down, so that the next call can say why
        cat > /root/enforce.sh <<'TRY'
#!/bin/sh
setenforce 1
systemctl restart incus-agent.service
sleep 25
if ! systemctl is-active --quiet incus-agent.service; then
  setenforce 0
  { systemctl status incus-agent.service --no-pager; ausearch -m avc -ts recent 2>/dev/null || journalctl -k --since -2min --no-pager | grep -i 'avc:'; } > /root/agent-denials.txt 2>&1
  systemctl restart incus-agent.service
fi
TRY
        chmod 0755 /root/enforce.sh
        systemd-run --on-active=3 --unit moi-e2e-enforce /root/enforce.sh
        touch /root/.selinux-tried
        exit 101
      fi
    else
      if [ ! -e /root/.selinux-asked ]; then
        case $manager in
          dnf) native selinux-policy-targeted policycoreutils policycoreutils-python-utils grubby ;;
          # one transaction: rpm's SELinux plugin fails on the policy's own package when the package
          # before it has just written /etc/selinux/config
          zypper) ZYPP_SINGLE_RPMTRANS=1 zypper --non-interactive install selinux-policy-targeted policycoreutils selinux-tools ;;
        esac
        sed -i 's/^SELINUX=.*/SELINUX=permissive/' /etc/selinux/config
        grep -q '^SELINUX=permissive' /etc/selinux/config || echo 'SELINUX=permissive' >> /etc/selinux/config
        grep -q '^SELINUXTYPE=' /etc/selinux/config || echo 'SELINUXTYPE=targeted' >> /etc/selinux/config
        # a kernel command line that turns it off, or (openSUSE) does not turn it on
        if command -v grubby >/dev/null 2>&1; then
          grubby --update-kernel ALL --remove-args "selinux=0 enforcing=0" || true
        fi
        if [ "$manager" = zypper ]; then
          add="security=selinux selinux=1"
          if [ -e /etc/kernel/cmdline ]; then
            sed -i "s/\$/ $add/" /etc/kernel/cmdline
            sdbootutil update-all-entries 2>/dev/null || sdbootutil add-all-kernels 2>/dev/null || true
          fi
          if [ -e /etc/default/grub ]; then
            sed -i "s/^GRUB_CMDLINE_LINUX_DEFAULT=\"\(.*\)\"/GRUB_CMDLINE_LINUX_DEFAULT=\"\1 $add\"/" /etc/default/grub
            grub2-mkconfig -o /boot/grub2/grub.cfg || true
          fi
          command -v grubby >/dev/null 2>&1 && grubby --update-kernel ALL --args "$add" || true
          ls /boot /boot/efi 2>/dev/null || true
        fi
        if command -v semanage >/dev/null 2>&1; then
          semanage fcontext -a -t bin_t '/usr/lib/systemd/incus-agent-setup' || true
        fi
        touch /.autorelabel /root/.selinux-asked
        again=1
      fi
    fi
    ;;
esac
if [ "$again" = 1 ]; then exit 100; fi
systemctl enable --now sshd 2>/dev/null || systemctl enable --now ssh
echo "prepared: $PRETTY_NAME, firewall $(firewall_here), SELinux $(selinux_here)$([ -e /root/.selinux-not-here ] && echo " (NOT PROVEN: the image has none)")"
