#!/bin/busybox sh
# PenixOS stage 1, the whole initrd: find the partition named penix-store,
# mount it as /nix/store on a tmpfs root and hand over to the system's init
# (init= on the kernel command line). Any failure drops to a shell.
/bin/busybox mkdir -p /proc /sys /dev /root
/bin/busybox mount -t proc proc /proc
/bin/busybox --install -s /bin
export PATH=/bin
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
# Boot milestones go to the kernel log: dmesg | grep penix:
mark() { echo "penix: $*" >/dev/kmsg; }
mark stage 1

fail() {
  echo "penix stage 1: $*" >/dev/console
  exec sh </dev/console >/dev/console 2>&1
}

# usb-storage waits 1 s before scanning a new stick by default; nothing here needs that.
modprobe -q usb_storage delay_use=0
for m in @modules@; do modprobe -q "$m"; done

# USB sticks take a few seconds to show up.
i=0
until uevent=$(grep -lx PARTNAME=penix-store /sys/class/block/*/uevent 2>/dev/null) && [ -n "$uevent" ]; do
  i=$((i + 1))
  [ $i -gt 300 ] && fail "no partition named penix-store after 30 s"
  sleep 0.1
done
store=/dev/$(basename "$(dirname "$(echo "$uevent" | head -n 1)")")
mark found store on $store

init=$(tr ' ' '\n' </proc/cmdline | sed -n 's/^init=//p')
[ -n "$init" ] || fail "no init= on the kernel command line"

mount -t tmpfs -o mode=0755 root /root
mkdir -p /root/nix/store /root/proc /root/sys /root/dev
# ponytail: read-only store; add a tmpfs overlay when Nix has to write on the live system.
mount -t squashfs -o ro "$store" /root/nix/store || fail "cannot mount $store"
for d in proc sys dev; do mount -o move /$d /root/$d; done
mark switch_root
exec switch_root /root "$init"
