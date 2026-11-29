# Bare PenixOS: no NixOS module system, no systemd as PID 1. A system is one
# attrset (see desktop.nix); this file turns it into a toplevel, an initrd, a
# unified kernel image (UKI) and a raw disk image to write to a USB stick.
#
# Boot: UEFI firmware runs the UKI from the ESP, stage1.sh (the initrd)
# mounts the squashfs store partition on a tmpfs root, init.sh lays out the
# root and execs busybox init, which runs /etc/inittab: sysinit, the
# services, and the session on tty1.
{ lib, pkgs }:
config:
let
  inherit (config) kernel session;
  busybox = pkgs.busybox;
  udev = pkgs.systemdMinimal;
  cache = import ../../nix/cache.nix;

  # Packages fetched on first use instead of shipped: a launcher of the same
  # name realises the store path (from the caches in /etc/nix/nix.conf) and runs it.
  # The path is kept as a string, so the package itself stays out of the image.
  launcher =
    pkg:
    let
      # Without its string context, so the package isn't a dependency of the launcher.
      exe = builtins.unsafeDiscardStringContext (lib.getExe pkg);
    in
    pkgs.writeShellScriptBin (baseNameOf exe) ''
      exe=${exe}
      if [ ! -e "$exe" ]; then
        i=0
        until [ -S /nix/var/nix/daemon-socket/socket ] || [ $i -gt 120 ]; do
          i=$((i + 1))
          sleep 0.5
        done
        notify-send -t 15000 "Downloading ${pkg.pname or pkg.name}" "It starts when the download is done."
        if ! err=$(nix-store --realise ${builtins.unsafeDiscardStringContext (toString pkg)} 2>&1 >/dev/null); then
          notify-send -u critical "Couldn't download ${pkg.pname or pkg.name}" "$(echo "$err" | tail -n 1)"
          exit 1
        fi
      fi
      exec "$exe" "$@"
    '';

  # Waits until Nix's database knows the store's own paths, which first boot
  # loads from the image; until then a client would see them as missing.
  nixDaemon = pkgs.writeScript "nix-daemon" ''
    #!${busybox}/bin/sh
    if [ ! -e /nix/var/nix/db/db.sqlite ]; then
      echo "penix: registering the store" >/dev/kmsg
      ${config.nix}/bin/nix-store --load-db </nix/store/nix-path-registration
      echo "penix: store registered" >/dev/kmsg
    fi
    exec ${config.nix}/bin/nix-daemon
  '';

  modules = pkgs.aggregateModules [ (lib.getOutput "modules" kernel) ];

  sw = pkgs.buildEnv {
    name = "penixos-sw";
    paths = config.packages ++ [ config.nix ] ++ map launcher config.onDemand ++ [
      (pkgs.runCommand "penixos-power" { } ''
        mkdir -p $out/bin
        for c in poweroff reboot halt; do ln -s ${busybox}/bin/busybox $out/bin/$c; done
      '')
    ];
  };

  firmware = pkgs.symlinkJoin {
    name = "penixos-firmware";
    paths = config.firmware;
  };

  root = pkgs.runCommand "penixos-lib" { } ''
    mkdir -p $out
    ln -s ${modules}/lib/modules $out/modules
    ln -s ${firmware}/lib/firmware $out/firmware
  '';

  # ponytail: fixed users and groups; generate them from config when a second user is needed.
  etc = config.etc or { } // {
    # ponytail: builds run as root without a sandbox; add nixbld users when PenixOS builds more than it substitutes.
    "nix/nix.conf" = ''
      build-users-group =
      sandbox = false
      experimental-features = nix-command flakes
      substituters = https://cache.nixos.org ${cache.url}
      trusted-public-keys = cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY= ${cache.publicKey}
    '';
    passwd = ''
      root:x:0:0:root:/root:${pkgs.bashInteractive}/bin/bash
      messagebus:x:4:4::/run/dbus:${pkgs.coreutils}/bin/false
      dhcpcd:x:6:6::/var/lib/dhcpcd:${pkgs.coreutils}/bin/false
      ${session.user}:x:1000:100::/home/${session.user}:${pkgs.bashInteractive}/bin/bash
    '';
    group = ''
      root:x:0:
      wheel:x:1:${session.user}
      kmem:x:2:
      messagebus:x:4:
      tty:x:5:
      dhcpcd:x:6:
      disk:x:7:
      audio:x:17:${session.user}
      input:x:24:${session.user}
      video:x:26:${session.user}
      render:x:27:${session.user}
      kvm:x:28:
      users:x:100:
    '';
    shadow = ''
      root::1::::::
      ${session.user}::1::::::
    '';
    "nsswitch.conf" = ''
      passwd: files
      group: files
      shadow: files
      hosts: files dns
    '';
    hosts = ''
      127.0.0.1 localhost
      ::1 localhost
    '';
    hostname = "penix\n";
    localtime = "${pkgs.tzdata}/share/zoneinfo/${config.timeZone or "UTC"}";
    "os-release" = ''
      NAME=PenixOS
      ID=penixos
      PRETTY_NAME=PenixOS
    '';
    profile = ''
      export PATH=/run/current-system/sw/bin
      export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
      export NIX_SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
      export FONTCONFIG_FILE=/etc/fonts/fonts.conf
      export LANG=C.UTF-8
      export XDG_DATA_DIRS=/run/current-system/sw/share
      export XCURSOR_PATH=/run/current-system/sw/share/icons
      export XDG_RUNTIME_DIR=/run/user/$(id -u)
      export LIBSEAT_BACKEND=seatd
    '';
    inittab = ''
      ::sysinit:/run/current-system/init sysinit
      ${lib.concatMapStrings (cmd: "::respawn:${cmd}\n") (lib.attrValues config.services ++ [ nixDaemon ])}
      tty1::respawn:/run/current-system/init session
      tty2::askfirst:-${pkgs.bashInteractive}/bin/bash
      ::ctrlaltdel:${busybox}/bin/reboot
      ::shutdown:/run/current-system/init shutdown
    '';
    "dbus-1/system.conf" = ''
      <!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
       "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
      <busconfig>
        <type>system</type>
        <user>messagebus</user>
        <listen>unix:path=/run/dbus/system_bus_socket</listen>
        <auth>EXTERNAL</auth>
        <policy context="default">
          <allow user="*"/>
          <deny own="*"/>
          <deny send_type="method_call"/>
          <allow send_type="signal"/>
          <allow send_requested_reply="true" send_type="method_return"/>
          <allow send_requested_reply="true" send_type="error"/>
          <allow receive_type="*"/>
          <allow send_destination="org.freedesktop.DBus" send_interface="org.freedesktop.DBus"/>
          <allow send_destination="org.freedesktop.DBus" send_interface="org.freedesktop.DBus.Introspectable"/>
          <allow send_destination="org.freedesktop.DBus" send_interface="org.freedesktop.DBus.Properties"/>
        </policy>
        <includedir>${sw}/share/dbus-1/system.d</includedir>
      </busconfig>
    '';
    "ssl/certs/ca-certificates.crt" = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
    "fonts/fonts.conf" = ''
      <?xml version="1.0"?>
      <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
      <fontconfig>
        <include>${pkgs.fontconfig.out}/etc/fonts/conf.d</include>
        <cachedir>${pkgs.makeFontsCache { fontDirectories = config.fonts; }}</cachedir>
        ${lib.concatMapStrings (font: "<dir>${font}</dir>") config.fonts}
      </fontconfig>
    '';
    "udev/rules.d" = pkgs.runCommand "penixos-udev-rules" { } ''
      mkdir $out
      for d in ${udev} ${sw}; do
        [ ! -d $d/lib/udev/rules.d ] || ln -sf $d/lib/udev/rules.d/* $out/
      done
    '';
  };

  # Strings are file contents; store paths are copied in as they are.
  etcDir = pkgs.linkFarm "penixos-etc" (
    lib.mapAttrs (
      name: value:
      if builtins.isString value && !lib.hasPrefix builtins.storeDir value then
        pkgs.writeText (baseNameOf name) value
      else
        value
    ) etc
  );

  toplevel = pkgs.runCommand "penixos" { } ''
    mkdir -p $out
    ln -s ${etcDir} $out/etc
    ln -s ${sw} $out/sw
    ln -s ${root} $out/lib
    ln -s ${config.mesa or pkgs.mesa} $out/opengl-driver
    substitute ${./init.sh} $out/init \
      --subst-var-by busybox ${busybox} \
      --subst-var-by udev ${udev} \
      --subst-var-by kmod ${pkgs.kmod} \
      --subst-var-by bash ${pkgs.bashInteractive} \
      --subst-var-by setpriv ${pkgs.util-linux}/bin/setpriv \
      --subst-var-by user ${session.user} \
      --subst-var-by command ${lib.escapeShellArg (lib.escapeShellArg session.command)}
    chmod +x $out/init
  '';

  initrdModules = [
    # USB sticks
    "xhci_pci"
    "ehci_pci"
    "ohci_pci"
    "uhci_hcd"
    "usb_storage"
    "uas"
    "sd_mod"
    # keyboard for the rescue shell
    "usbhid"
    "hid_generic"
    "atkbd"
    # virtual machines
    "virtio_pci"
    "virtio_blk"
    "virtio_scsi"
    "squashfs"
    # the writable layer
    "ext4"
    "overlay"
  ];

  initrdModulesTree = pkgs.makeModulesClosure {
    kernel = modules;
    inherit firmware;
    allowMissing = true;
    rootModules = initrdModules;
  };

  initrd = pkgs.makeInitrdNG {
    name = "penixos-initrd";
    compressor = "zstd";
    contents = [
      {
        source = pkgs.writeScript "init" (
          builtins.replaceStrings [ "@modules@" ] [ (toString initrdModules) ] (builtins.readFile ./stage1.sh)
        );
        target = "/init";
      }
      {
        source = "${busybox}/bin/busybox";
        target = "/bin/busybox";
      }
      {
        source = "${initrdModulesTree}/lib/modules";
        target = "/lib/modules";
      }
      # First boot makes the penix-data partition.
      {
        source = "${pkgs.util-linux}/bin/sfdisk";
        target = "/usr/bin/sfdisk";
      }
      {
        source = "${pkgs.e2fsprogs}/bin/mke2fs";
        target = "/usr/bin/mke2fs";
      }
    ];
  };

  efiArch = pkgs.stdenv.hostPlatform.efiArch;

  # The boot splash: the UEFI stub draws it before the kernel starts, and the
  # kernel leaves it up (deferred console takeover) until Hyprland draws.
  splash =
    pkgs.runCommand "penixos-splash.bmp"
      {
        nativeBuildInputs = [
          pkgs.librsvg
          pkgs.imagemagick
        ];
      }
      ''
        rsvg-convert -w ${toString config.splash.size} -h ${toString config.splash.size} ${config.splash.svg} -o logo.png
        magick logo.png -background '#${config.splash.background}' -flatten -type TrueColor BMP3:$out
      '';

  uki = pkgs.runCommand "penixos.efi" { nativeBuildInputs = [ pkgs.systemdUkify ]; } ''
    ukify build \
      --splash=${splash} \
      --stub=${pkgs.systemdUkify}/lib/systemd/boot/efi/linux${efiArch}.efi.stub \
      --linux=${kernel}/${kernel.target} \
      --initrd=${initrd}/initrd \
      --os-release=@${pkgs.writeText "os-release" etc."os-release"} \
      --cmdline=${lib.escapeShellArg "init=${toplevel}/init ${config.cmdline}"} \
      --output=$out
  '';

  # 128 KiB blocks rather than make-squashfs.nix's 1 MiB: programs read the
  # store a page at a time on boot, and each read decompresses a whole block.
  store =
    pkgs.runCommand "penixos-store.squashfs"
      {
        nativeBuildInputs = [ pkgs.squashfsTools ];
        closure = pkgs.closureInfo { rootPaths = [ toplevel ]; };
      }
      ''
        # Nix's database entries for the store's paths, loaded on first boot.
        cp $closure/registration nix-path-registration
        mksquashfs $(cat $closure/store-paths) nix-path-registration $out -keep-as-directory -all-root -no-hardlinks \
          -b 131072 -comp zstd -Xcompression-level 19 -quiet
      '';

  # GPT: an ESP with the UKI as the fallback boot loader, then the store.
  image =
    pkgs.runCommand "penixos.img"
      {
        nativeBuildInputs = [
          pkgs.dosfstools
          pkgs.mtools
          pkgs.util-linux
        ];
      }
      ''
        mkfs.vfat -F 32 -n PENIX -C esp.img $((128 * 1024))
        mmd -i esp.img ::/EFI ::/EFI/BOOT
        mcopy -i esp.img ${uki} ::/EFI/BOOT/BOOT${lib.toUpper efiArch}.EFI
        store_mib=$(( ($(stat -c %s ${store}) + 1048575) / 1048576 ))
        truncate -s $((1 + 128 + store_mib + 1))M $out
        sfdisk --no-reread --no-tell-kernel $out <<EOF
        label: gpt
        start=1MiB, size=128MiB, type=uefi, name=ESP
        start=129MiB, size=''${store_mib}MiB, type=linux, name=penix-store
        EOF
        dd if=esp.img of=$out bs=1M seek=1 conv=notrunc status=none
        dd if=${store} of=$out bs=1M seek=129 conv=notrunc status=none
      '';
in
{
  inherit
    toplevel
    initrd
    uki
    image
    ;
  # Everything the launchers fetch, for pushing to the binary cache.
  onDemand = pkgs.linkFarmFromDrvs "penixos-on-demand" config.onDemand;
}
