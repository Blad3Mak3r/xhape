#!/usr/bin/env bash
# Prepare an optional Windows 11 KVM/libvirt host; never create a VM or modify groups automatically.
set -euo pipefail
if [[ ${1:-} == --help ]]; then
    echo 'Usage: scripts/setup-windows-vm.sh (Debian/Ubuntu x86_64)'
    exit 0
fi
if (( $# != 0 )); then exit 2; fi
if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]] || ! command -v apt-get >/dev/null; then
    echo 'Debian/Ubuntu x86_64 required.' >&2; exit 1
fi
if (( EUID == 0 )); then echo 'Run as a regular user.' >&2; exit 1; fi
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
    qemu-system-x86 qemu-system-gui qemu-utils libvirt-daemon-system libvirt-clients \
    libvirt-daemon-driver-qemu libvirt-daemon-config-network dnsmasq-base \
    virtinst virt-manager ovmf swtpm swtpm-tools openssh-client
if [[ ! -e /dev/kvm ]]; then
    echo 'KVM device unavailable. Check CPU virtualization in firmware and kernel modules.' >&2
    exit 1
fi
if [[ ! -r /dev/kvm || ! -w /dev/kvm ]] || ! virsh -c qemu:///system list >/dev/null 2>&1; then
    echo 'Check libvirt service and user access. If needed, run:' >&2
    echo '  sudo usermod -aG kvm,libvirt "$USER"  # then log out and back in' >&2
    exit 1
fi
virsh -c qemu:///system list --all
echo 'Host ready. Use virt-manager to create Windows 11 with UEFI, TPM 2.0 and your licensed ISO.'
echo 'See scripts/README.md for guest setup and remote validation.'
