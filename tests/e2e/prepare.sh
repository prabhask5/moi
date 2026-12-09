#!/usr/bin/env bash
# First in every end-to-end VM: says what is running, and makes the image the machine its
# distribution's installer leaves — nothing is switched off, and what an installed system has on is
# on. An image built for containers and VMs may come without firewalld or with SELinux not enforcing;
# a Fedora, Rocky or openSUSE server has both. Exit code 100 asks tests/e2e/run.sh for a reboot and
# another run of this script. Runs as root inside a throwaway VM.
set -euxo pipefail
. /root/lib.sh
versions

again=0
case $manager in
  apt) apt-get update -q ;;
  pacman)
    # a rolling system is brought up to date as a whole before anything is installed (never
    # `pacman -Sy <package>`); a new kernel needs a boot before its modules can be loaded
    if [ ! -e /root/.updated ]; then
      pacman -Syu --noconfirm
      touch /root/.updated
      [ -d "/usr/lib/modules/$(uname -r)" ] || again=1
    fi
    ;;
esac
# what the test itself uses, and what every server has: sshd, and a way to copy files to it
case $manager in
  apt) native openssh-server openssh-client rsync curl python3 ;;
  dnf) native openssh-server openssh-clients rsync curl python3 ;;
  pacman) native openssh rsync curl python ;;
  zypper) native openssh rsync curl python3 ;;
esac

case "$ID" in
  fedora | rocky | opensuse*)
    # the firewall of an installed system
    command -v firewall-cmd >/dev/null 2>&1 || native firewalld
    systemctl enable --now firewalld
    firewall-cmd --state
    # SELinux, enforcing with the distribution's own policy
    if [ "$(selinux_here)" != enforcing ]; then
      if [ -e /root/.selinux-asked ]; then
        echo "SELinux is not enforcing after the reboot that should have turned it on" >&2
        cat /proc/cmdline; cat /etc/selinux/config || true
        exit 1
      fi
      case $manager in
        dnf) native selinux-policy-targeted policycoreutils policycoreutils-python-utils grubby ;;
        zypper) native selinux-policy-targeted policycoreutils selinux-tools restorecond || native selinux-policy-targeted policycoreutils ;;
      esac
      sed -i 's/^SELINUX=.*/SELINUX=enforcing/' /etc/selinux/config
      grep -q '^SELINUX=enforcing' /etc/selinux/config || echo 'SELINUX=enforcing' >> /etc/selinux/config
      grep -q '^SELINUXTYPE=' /etc/selinux/config || echo 'SELINUXTYPE=targeted' >> /etc/selinux/config
      # a kernel command line that turns it off, or (openSUSE) does not turn it on
      if command -v grubby >/dev/null 2>&1; then
        grubby --update-kernel ALL --remove-args "selinux=0 enforcing=0" || true
        if [ "$manager" = zypper ]; then grubby --update-kernel ALL --args "security=selinux selinux=1" || true; fi
      fi
      touch /.autorelabel /root/.selinux-asked
      again=1
    fi
    ;;
esac
if [ "$again" = 1 ]; then exit 100; fi
systemctl enable --now sshd 2>/dev/null || systemctl enable --now ssh
echo "prepared: $PRETTY_NAME, firewall $(firewall_here), SELinux $(selinux_here)"
