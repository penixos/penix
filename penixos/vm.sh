#!/bin/sh
# Boot PenixOS in a QEMU/KVM window on x86_64 Linux, from a 16 GB virtual USB
# stick holding the image, like a stick you flashed it to.
#
#   penixos/vm.sh [--fresh] [IMAGE]
#
# Without IMAGE it downloads the latest prebuilt image (about 1 GB) from
# cache.penix.dev into ~/.cache/penixos, and only again when it changes.
# The stick keeps what PenixOS writes (its /home and downloaded packages)
# between runs, until the image changes; --fresh starts from a blank stick, so
# PenixOS goes through its first boot again. The welcome notification says how
# long the boot took after the kernel started.
#
# Needs QEMU and UEFI firmware (Arch/Omarchy: pacman -S qemu-desktop edk2-ovmf).
# Click into the window and press Ctrl+Alt+G so SUPER shortcuts reach the guest.
# Without working host GL, swap virtio-vga-gl/gl=on for virtio-vga/gl=off.
set -eu

fresh=
[ "${1:-}" = --fresh ] && { fresh=1; shift; }
dir=${XDG_CACHE_HOME:-$HOME/.cache}/penixos
mkdir -p "$dir"

image=${1:-}
if [ -z "$image" ]; then
  image=$dir/penixos-x86_64.img
  echo "vm.sh: fetching the latest image into $dir"
  # -R keeps the server's date on the file; -z then downloads only a newer one.
  zst=$dir/penixos-x86_64.img.zst
  [ -f "$zst" ] && since="-z $zst" || since=
  before=$(stat -c %Y "$zst" 2>/dev/null || true)
  # shellcheck disable=SC2086
  curl -fLR --progress-bar $since -o "$zst" https://cache.penix.dev/images/penixos-x86_64.img.zst
  if [ ! -f "$image" ] || [ "$(stat -c %Y "$zst")" != "$before" ]; then
    zstd -dqf "$zst" -o "$image"
  fi
fi
image=$(realpath "$image")

# The stick: a copy-on-write layer over the image, so the image itself never changes.
stick=$dir/stick.qcow2
if [ -n "$fresh" ] || [ ! -f "$stick" ] || [ "$image" -nt "$stick" ] ||
  ! qemu-img info "$stick" | grep -qxF "backing file: $image"; then
  rm -f "$stick"
  qemu-img create -q -f qcow2 -b "$image" -F raw "$stick" 16G
  echo "vm.sh: blank stick, so PenixOS does its first boot"
fi

for fw in /usr/share/edk2/x64/OVMF_CODE.4m.fd /usr/share/OVMF/OVMF_CODE_4M.fd \
  /usr/share/OVMF/OVMF_CODE.fd /usr/share/qemu/edk2-x86_64-code.fd; do
  [ -f "$fw" ] && break
done
[ -f "$fw" ] || { echo "vm.sh: no OVMF firmware found; install edk2-ovmf" >&2; exit 1; }

# Without KVM (VT-x off in the BIOS) QEMU emulates the CPU: it works, slowly.
if [ -w /dev/kvm ]; then accel="-enable-kvm -cpu host"; else accel="-cpu max"; fi

# shellcheck disable=SC2086
exec qemu-system-x86_64 $accel -machine q35 -smp 4 -m 4G \
  -drive if=pflash,format=raw,readonly=on,file="$fw" \
  -device qemu-xhci -device usb-tablet \
  -drive if=none,id=stick,format=qcow2,file="$stick" -device usb-storage,drive=stick \
  -device virtio-vga-gl -display gtk,gl=on \
  -nic user,model=virtio-net-pci
