#!@busybox@/bin/sh
# PenixOS stage 2. As PID 1 (no argument) it lays out the tmpfs root and
# becomes busybox init; /etc/inittab calls it back for the other steps.
export PATH=@busybox@/bin
mark() { echo "penix: $*" >/dev/kmsg; }

case ${1:-} in
"")
  mark stage 2
  top=$(dirname "$0")
  mkdir -p /run/user /tmp /var/empty /var/lib/dhcpcd /var/lib/iwd /usr /home /root /dev/pts /dev/shm
  chmod 1777 /tmp
  mount -t devpts devpts /dev/pts -o gid=5,mode=620,ptmxmode=666
  mount -t tmpfs shm /dev/shm -o mode=1777
  cp -rL "$top/etc" /etc
  chmod -R u+w /etc
  chmod 600 /etc/shadow
  ln -s "$top" /run/current-system
  ln -s "$top/opengl-driver" /run/opengl-driver
  ln -s "$top/lib" /lib
  ln -s /run /var/run
  echo @kmod@/bin/modprobe >/proc/sys/kernel/modprobe
  # busybox init's PATH is /sbin:/usr/sbin:/bin:/usr/bin; this also gives /bin/sh and /usr/bin/env.
  for d in /bin /sbin /usr/bin /usr/sbin; do ln -s "$top/sw/bin" $d; done
  exec init
  ;;
sysinit)
  hostname -F /etc/hostname
  ip link set lo up
  @udev@/lib/systemd/systemd-udevd --daemon
  @udev@/bin/udevadm trigger --action=add --type=subsystems
  @udev@/bin/udevadm trigger --action=add --type=devices
  mark udev triggered
  @udev@/bin/udevadm settle
  mkdir -p /run/dbus
  mark sysinit done
  ;;
session)
  mark session
  user=@user@
  uid=$(id -u $user)
  mkdir -p /run/user/$uid /home/$user
  chown $user:users /run/user/$uid /home/$user
  chmod 700 /run/user/$uid
  cd /home/$user
  # The session's log goes to a file, so no text lands on the screen before Hyprland draws.
  exec >/run/user/$uid/session.log 2>&1
  exec env -i HOME=/home/$user USER=$user LOGNAME=$user TERM=linux \
    @setpriv@ --reuid=$user --regid=users --init-groups \
    @bash@/bin/bash -lc "exec "@command@
  ;;
shutdown)
  killall5 -15
  sleep 1
  killall5 -9
  sync
  umount -a -r
  ;;
esac
