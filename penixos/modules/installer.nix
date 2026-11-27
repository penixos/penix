{
  config,
  lib,
  pkgs,
  modulesPath,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.penixos.installer;

  install = pkgs.writeShellApplication {
    name = "penixos-install";
    runtimeInputs = [
      pkgs.util-linux
      pkgs.gptfdisk
      pkgs.coreutils
      pkgs.gnugrep
      pkgs.systemd
    ];
    text = ''
      usage() {
        echo "usage: penixos-install [--disk DEVICE] [--yes] [--poweroff]" >&2
        exit 2
      }
      disk="" yes="" after=""
      while [ $# -gt 0 ]; do
        case "$1" in
          --disk) disk="$2"; shift 2 ;;
          --yes) yes=1; shift ;;
          --poweroff) after=poweroff; shift ;;
          *) usage ;;
        esac
      done

      image=$(echo ${cfg.image}/*.raw)
      boot_disk=$(lsblk -no PKNAME "$(findmnt -no SOURCE /iso 2>/dev/null || echo /dev/null)" 2>/dev/null || true)

      if [ -z "$disk" ]; then
        mapfile -t candidates < <(lsblk -dpno NAME,TYPE,RO | grep ' disk *0$' | cut -d' ' -f1 | grep -v "^/dev/''${boot_disk:-none}$")
        if [ ''${#candidates[@]} -eq 0 ]; then
          echo "penixos-install: no disk to install to" >&2
          exit 1
        fi
        lsblk -dpo NAME,SIZE,MODEL "''${candidates[@]}"
        if [ ''${#candidates[@]} -eq 1 ]; then
          disk=''${candidates[0]}
        else
          read -r -p "Install PenixOS to which disk? " disk
        fi
      fi

      if [ -z "$yes" ]; then
        read -r -p "This erases every partition on $disk. Continue? [y/N] " answer
        [ "$answer" = y ] || [ "$answer" = Y ] || exit 1
      fi

      start=$(date +%s%N)
      wipefs -aq "$disk"
      dd if="$image" of="$disk" bs=16M oflag=direct conv=fsync status=progress
      sgdisk -e "$disk" >/dev/null
      partprobe "$disk" 2>/dev/null || true
      sync
      end=$(date +%s%N)
      echo "penixos-install: wrote $(du -h --apparent-size "$image" | cut -f1) to $disk in $(( (end - start) / 1000000 )) ms"

      if [ "$after" = poweroff ]; then
        systemctl poweroff
      else
        echo "Remove the installer and reboot."
      fi
    '';
  };
in
{
  imports = [
    (modulesPath + "/installer/cd-dvd/iso-image.nix")
    (modulesPath + "/profiles/minimal.nix")
  ];

  options.penixos.installer = {
    image = mkOption {
      type = types.package;
      description = "The PenixOS disk image (a directory holding one .raw file) that penixos-install writes.";
    };
    autoInstallDisk = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "/dev/vda";
      description = "Install to this disk without asking as soon as the installer boots, then power off. For unattended installs and tests.";
    };
  };

  config = {
    isoImage.makeEfiBootable = true;
    isoImage.makeUsbBootable = pkgs.stdenv.hostPlatform.isx86;
    isoImage.squashfsCompression = "zstd -Xcompression-level 6";
    image.baseName = lib.mkForce "penixos-installer";

    networking.hostName = "penixos-installer";
    services.getty.autologinUser = "root";
    environment.systemPackages = [ install ];
    programs.bash.loginShellInit = lib.mkIf (cfg.autoInstallDisk == null) ''
      if [ "$(tty)" = /dev/tty1 ]; then penixos-install; fi
    '';

    systemd.services.penixos-auto-install = lib.mkIf (cfg.autoInstallDisk != null) {
      description = "Install PenixOS to ${cfg.autoInstallDisk}";
      wantedBy = [ "multi-user.target" ];
      serviceConfig.Type = "oneshot";
      script = "${lib.getExe install} --disk ${cfg.autoInstallDisk} --yes --poweroff";
    };

    system.stateVersion = lib.trivial.release;
  };
}
