# shellcheck shell=bash
# The virtual machines of the end-to-end tests (Incus + KVM), for tests/e2e/run.sh and
# tests/e2e/whole.sh: which image each system is, a machine launched as its installer leaves it,
# scripts run in it. Expects $moi (the binary) and $here (this directory).

image_of() {
    case $1 in
        ubuntu) echo images:ubuntu/24.04/cloud ;;
        debian) echo images:debian/13/cloud ;;
        fedora) echo images:fedora/44/cloud ;;
        rocky) echo images:rockylinux/10/cloud ;;
        arch) echo images:archlinux/current/cloud ;;
        opensuse) echo images:opensuse/16.0/cloud ;;
        *) echo "unknown system $1 (ubuntu debian fedora rocky arch opensuse)" >&2; exit 2 ;;
    esac
}

up() {
    # the agent answers once the machine is up
    local answered=0
    for _ in $(seq 180); do
        if sudo incus exec "$1" -- true 2>/dev/null; then answered=1; break; fi
        sleep 5
    done
    if [ "$answered" = 0 ]; then
        # what the machine printed while it started says why
        sudo incus info "$1" || true
        sudo incus console "$1" --show-log | tail -n 120 || true
        echo "$1 did not come up" >&2
        exit 1
    fi
    sudo incus exec "$1" -- sh -c 'command -v cloud-init >/dev/null && cloud-init status --wait || true'
    sudo incus exec "$1" -- systemctl is-system-running --wait || true
}

run_in() {
    local vm=$1 script=$2
    shift 2
    sudo incus file push "$here/lib.sh" "$vm/root/lib.sh" --mode 0644
    sudo incus file push "$here/$script" "$vm/root/$script" --mode 0755
    sudo incus exec "$vm" -- "/root/$script" "$@"
}

launch() {
    local vm=$1 image
    # MOI_E2E_IMAGE: another image of the same system, for trying a release before the table names it
    image=${MOI_E2E_IMAGE:-$(image_of "$2")}
    # a VM of this name left by an attempt before (the stage's retry resets the checkout, not Incus):
    # it is this script's own, and gone before the new one is made
    sudo incus delete --force "$vm" 2>/dev/null || true
    # Secure Boot off: not every image is signed for it, and nothing here is about the boot loader
    sudo incus init "$image" "$vm" --vm -c limits.cpu=2 -c limits.memory=3GiB -c security.secureboot=false -d root,size=14GiB
    # the agent's files on a disk of their own: a kernel without 9p (Rocky's) finds them nowhere else
    sudo incus config device add "$vm" agent disk source=agent:config
    sudo incus start "$vm"
    up "$vm"
    sudo incus file push "$moi" "$vm/usr/local/bin/moi" --mode 0755
    # the label of its place, as install.sh gives it
    sudo incus exec "$vm" -- sh -c 'command -v restorecon >/dev/null 2>&1 && restorecon /usr/local/bin/moi || true'
    # the system as its installer leaves it; a reboot where that takes one (a new kernel, SELinux's labels)
    for _ in 1 2 3 4 5; do
        code=0
        run_in "$vm" prepare.sh || code=$?
        if [[ $code == 0 ]]; then return; fi
        # 101: it is trying something that takes the agent away for a moment; ask again, without a boot
        if [[ $code == 101 ]]; then sleep 75; up "$vm"; continue; fi
        if [[ $code != 100 ]]; then exit "$code"; fi
        sudo incus restart "$vm" || true
        # SELinux labels the whole disk on the next boot and boots once more by itself
        sleep 60
        up "$vm"
    done
    echo "$vm was not ready after five tries" >&2
    exit 1
}

# Incus on the runner, and the VMs' bridge let through Docker's firewall.
vm_host_ready() {
    if ! command -v incus >/dev/null; then
        sudo apt-get update -q
        sudo apt-get install -y -q incus qemu-system-x86 genisoimage
        # genisoimage: Incus builds the disk with the agent's files with it (`agent:config`)
    fi
    sudo incus admin init --auto
    # Everything a VM downloads goes through the runner's NAT. A segment conntrack finds outside
    # the TCP window it marks INVALID and leaves untranslated, so it reaches the runner itself,
    # which answers with a reset: `connection reset by peer` in the middle of a download (13 of 57
    # VM jobs, Docker Hub's CDN, GitHub and download.docker.com alike; none in 30 jobs that pulled
    # on the runner directly). Liberal tracking keeps such a segment in the connection.
    sudo modprobe nf_conntrack
    sudo sysctl -qw net.netfilter.nf_conntrack_tcp_be_liberal=1
    # Docker on the runner drops forwarded packets that are not its own: let the VMs' bridge through
    if sudo iptables -S DOCKER-USER >/dev/null 2>&1; then
        sudo iptables -I DOCKER-USER -i incusbr0 -j ACCEPT
        sudo iptables -I DOCKER-USER -o incusbr0 -j ACCEPT
    fi
    # "Outside" for a container in a VM (lib.sh containers_reach): a page on this runner, which is
    # the VMs' gateway, so a container's way out through the VM's firewall and NAT is what is tested.
    # A site on the internet tested that and the internet: download.docker.com and the public
    # resolvers moi gives the server failed 12 runs in five days (`wget: bad address`, `Connection
    # reset by peer`) with nothing wrong in the VM.
    local outside gw
    outside=$(mktemp -d)
    echo "outside" > "$outside/index.html"
    gw=$(ip -4 -o addr show incusbr0 | awk '{print $4}' | cut -d/ -f1)
    nohup python3 -m http.server 8099 --bind "$gw" --directory "$outside" >/dev/null 2>&1 &
    for _ in $(seq 10); do curl -fsS "http://$gw:8099/" >/dev/null && return 0; sleep 1; done
    echo "the page the VMs reach as outside did not start on $gw:8099" >&2
    return 1
}
