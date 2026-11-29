#!/bin/sh
# Write a PenixOS image to a USB stick, on macOS or Linux.
#
#   penixos/flash.sh [-n] IMAGE DISK      DISK: disk4 / /dev/disk4 (macOS), sdb / /dev/sdb (Linux)
#   penixos/flash.sh                      list the disks it would accept
#
# -n prints what it would do and writes nothing. It only accepts whole,
# external, non-virtual disks and asks you to type the disk's name first.
# Build the image with: nix build .#image  (result is the raw disk image)
set -eu

die() { echo "penix-flash: $*" >&2; exit 1; }

dry=
[ "${1:-}" = -n ] && { dry=1; shift; }

if [ $# -eq 0 ]; then
  case $(uname) in
    Darwin) diskutil list external physical ;;
    *) lsblk -dpo NAME,SIZE,RM,TRAN,MODEL ;;
  esac
  exit 0
fi
[ $# -eq 2 ] || die "usage: $0 [-n] IMAGE DISK"

image=$1
[ -f "$image" ] || die "no such image: $image"
image_size=$(wc -c <"$image" | tr -d ' ')
name=${2#/dev/}

[ "$(id -u)" -eq 0 ] && sudo= || sudo=sudo

case $(uname) in
  Darwin)
    plist=$(diskutil info -plist "$name") || die "no such disk: $name"
    key() { printf '%s' "$plist" | plutil -extract "$1" raw - 2>/dev/null; }
    [ "$(key WholeDisk)" = true ] || die "$name is a partition; give the whole disk (e.g. disk4)"
    [ "$(key Internal)" = false ] || die "$name is an internal disk"
    # PENIX_FLASH_ALLOW_VIRTUAL=1 lets the script write to an attached disk image, for testing it.
    [ "$(key VirtualOrPhysical)" != Virtual ] || [ "${PENIX_FLASH_ALLOW_VIRTUAL:-}" = 1 ] ||
      die "$name is a virtual disk"
    disk_size=$(key Size)
    model=$(key MediaName)
    target=/dev/r$name
    ;;
  Linux)
    dev=/dev/$name
    [ "$(lsblk -dno TYPE "$dev" 2>/dev/null)" = disk ] || die "$dev is not a whole disk"
    [ "$(lsblk -dno RM "$dev" | tr -d ' ')" = 1 ] || [ "$(lsblk -dno TRAN "$dev" | tr -d ' ')" = usb ] ||
      die "$dev is neither removable nor on USB"
    disk_size=$(lsblk -bdno SIZE "$dev" | tr -d ' ')
    model=$(lsblk -dno MODEL "$dev")
    target=$dev
    ;;
  *) die "unsupported OS: $(uname)" ;;
esac

[ "$image_size" -le "$disk_size" ] || die "image ($image_size bytes) is larger than $name ($disk_size bytes)"

echo "Image: $image ($((image_size / 1048576)) MiB)"
echo "Disk:  $name, $model, $((disk_size / 1000000000)) GB. EVERYTHING ON IT WILL BE ERASED."
[ -n "$dry" ] && { echo "Dry run: would write $image to $target"; exit 0; }

printf 'Type %s to continue: ' "$name"
read -r answer
[ "$answer" = "$name" ] || die "aborted"

case $(uname) in
  Darwin) diskutil unmountDisk "$name" ;;
  Linux) lsblk -lnpo NAME,MOUNTPOINT "$dev" | awk '$2 != "" {print $1}' | xargs -r $sudo umount ;;
esac
$sudo dd if="$image" of="$target" bs=4194304 status=progress
sync
case $(uname) in
  Darwin) diskutil eject "$name" ;;
  Linux) $sudo eject "$dev" 2>/dev/null || true ;;
esac
echo "Done: $name boots PenixOS on UEFI machines with Secure Boot off."
