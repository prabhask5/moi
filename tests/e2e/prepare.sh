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
  zypper) zypper --non-interactive refresh ;;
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
        cat /proc/cmdline; cat /etc/selinux/config || true
        if [ "$manager" = zypper ]; then
          # the image of openSUSE comes without SELinux; an installed Leap has it. Said, not hidden:
          # the run goes on and its last line says that SELinux was not on
          echo "NOT PROVEN: SELinux could not be turned on in this image of $PRETTY_NAME"
          touch /root/.selinux-not-here
        else
          echo "SELinux is not enforcing after the reboot that should have turned it on" >&2
          exit 1
        fi
      else
        case $manager in
          dnf) native selinux-policy-targeted policycoreutils policycoreutils-python-utils grubby ;;
          # one transaction: rpm's SELinux plugin fails on the policy's own package when the package
          # before it has just written /etc/selinux/config
          zypper) ZYPP_SINGLE_RPMTRANS=1 zypper --non-interactive install selinux-policy-targeted policycoreutils selinux-tools ;;
        esac
        sed -i 's/^SELINUX=.*/SELINUX=enforcing/' /etc/selinux/config
        grep -q '^SELINUX=enforcing' /etc/selinux/config || echo 'SELINUX=enforcing' >> /etc/selinux/config
        grep -q '^SELINUXTYPE=' /etc/selinux/config || echo 'SELINUXTYPE=targeted' >> /etc/selinux/config
        # a kernel command line that turns it off, or (openSUSE) does not turn it on
        if command -v grubby >/dev/null 2>&1; then
          grubby --update-kernel ALL --remove-args "selinux=0 enforcing=0" || true
        fi
        if [ "$manager" = zypper ]; then
          add="security=selinux selinux=1 enforcing=1"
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
        # The way into this VM is Incus's agent, which the image starts from files that come off a
        # disk without labels: a confined init may not run those. They get the label programs
        # have, as a package would give them; nothing of SELinux is loosened.
        systemctl cat incus-agent.service || true
        ls -l /usr/lib/systemd/incus-agent* /run/incus_agent 2>/dev/null || true
        if command -v semanage >/dev/null 2>&1; then
          semanage fcontext -a -t bin_t '/usr/lib/systemd/incus-agent-setup' || true
        fi
        mkdir -p /etc/systemd/system/incus-agent.service.d
        printf '[Service]\nExecStartPre=-/usr/bin/chcon -R -t bin_t /run/incus_agent\n' > /etc/systemd/system/incus-agent.service.d/labels.conf
        touch /.autorelabel /root/.selinux-asked
        again=1
      fi
    fi
    ;;
esac
if [ "$again" = 1 ]; then exit 100; fi
systemctl enable --now sshd 2>/dev/null || systemctl enable --now ssh
echo "prepared: $PRETTY_NAME, firewall $(firewall_here), SELinux $(selinux_here)$([ -e /root/.selinux-not-here ] && echo " (NOT PROVEN: the image has none)")"
