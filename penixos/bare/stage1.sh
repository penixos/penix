#!/bin/busybox sh
# PenixOS stage 1, the whole initrd: find the partition named penix-store,
# put a writable layer from penix-data over it as /nix/store on a tmpfs root,
# and hand over to the system's init (init= on the kernel command line).
# Any failure drops to a shell.
/bin/busybox mkdir -p /proc /sys /dev /root
/bin/busybox mount -t proc proc /proc
/bin/busybox --install -s /bin
export PATH=/bin
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
# Boot milestones go to the kernel log: dmesg | grep penix:
mark() { echo "penix: $*" >/dev/kmsg; }
mark stage 1

# On the screen: /dev/console is the serial port, which keeps boot text off it.
fail() {
  echo "penix stage 1: $*" >/dev/tty1
  exec sh </dev/tty1 >/dev/tty1 2>&1
}

# The device of the partition with this GPT name, if any.
part() {
  uevent=$(grep -lx "PARTNAME=$1" /sys/class/block/*/uevent 2>/dev/null | head -n 1)
  [ -n "$uevent" ] && echo "/dev/$(basename "$(dirname "$uevent")")"
}

# usb-storage waits 1 s before scanning a new stick by default; nothing here needs that.
modprobe -q usb_storage delay_use=0
for m in @modules@; do modprobe -q "$m"; done

# USB sticks take a few seconds to show up.
i=0
until store=$(part penix-store); do
  i=$((i + 1))
  [ $i -gt 300 ] && fail "no partition named penix-store after 30 s"
  sleep 0.1
done
mark found store on $store

init=$(tr ' ' '\n' </proc/cmdline | sed -n 's/^init=//p')
[ -n "$init" ] || fail "no init= on the kernel command line"

# First boot: the stick's free space after the image becomes penix-data, which
# keeps the writable store, Nix's database and /home. Only the disk holding
# penix-store is touched, and only a partition made here is formatted.
boot=normal
data=$(part penix-data)
if [ -z "$data" ]; then
  disk=/dev/$(basename "$(dirname "$(readlink -f "/sys/class/block/$(basename "$store")")")")
  mark creating penix-data on $disk
  # The image's backup GPT sits where the image ends; move it to the end of the disk first.
  if /usr/bin/sfdisk -q --relocate gpt-bak-std "$disk" &&
    echo 'type=linux, name=penix-data' | /usr/bin/sfdisk -q --append "$disk"; then
    i=0
    until data=$(part penix-data) || [ $i -gt 50 ]; do
      i=$((i + 1))
      sleep 0.1
    done
    # -F: a re-flashed stick can hold an old file system here, and nobody can answer a prompt.
    if [ -n "$data" ] && /usr/bin/mke2fs -F -q -t ext4 -L penix-data "$data"; then
      boot=first
      mark made penix-data on $data
    else
      data=
    fi
  fi
fi

mount -t tmpfs -o mode=0755 root /root
mkdir -p /root/nix/.ro-store /root/nix/.rw /root/nix/store /root/nix/var /root/home /root/run/penix /root/proc /root/sys /root/dev
if [ -z "$data" ] || ! mount -t ext4 "$data" /root/nix/.rw; then
  # No room on the disk (or no disk to write to): a RAM layer, gone at power-off.
  mount -t tmpfs -o mode=0755 rw /root/nix/.rw
  boot=ram
fi
mkdir -p /root/nix/.rw/store /root/nix/.rw/work /root/nix/.rw/var /root/nix/.rw/home
mount -t squashfs -o ro "$store" /root/nix/.ro-store || fail "cannot mount $store"
mount -t overlay overlay -o lowerdir=/root/nix/.ro-store,upperdir=/root/nix/.rw/store,workdir=/root/nix/.rw/work /root/nix/store ||
  fail "cannot mount the store overlay"
mount -o bind /root/nix/.rw/var /root/nix/var
mount -o bind /root/nix/.rw/home /root/home
echo $boot >/root/run/penix/boot
mark store mounted, $boot boot

for d in proc sys dev; do mount -o move /$d /root/$d; done
mark switch_root
exec switch_root /root "$init"
