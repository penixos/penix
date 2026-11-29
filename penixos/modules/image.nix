{
  config,
  lib,
  pkgs,
  modulesPath,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.penixos.image;
  efiArch = config.nixpkgs.hostPlatform.efiArch;
  toplevel = config.system.build.toplevel;
  registration = pkgs.closureInfo { rootPaths = [ toplevel ]; };
  dir = cfg.configDirectory;
in
{
  imports = [ (modulesPath + "/image/repart.nix") ];

  options.penixos.image = {
    configDirectory = mkOption {
      type = types.str;
      default = "/etc/penixos";
      description = "Git repository holding this system's configuration flake, created on first boot from configTemplate.";
    };
    configTemplate = mkOption {
      type = types.nullOr types.package;
      default = null;
      description = "Directory copied to the configuration directory on first boot, when it has no flake yet: the flake this system is rebuilt from.";
    };
  };

  config = {
    boot.loader.systemd-boot.enable = true;
    boot.loader.efi.canTouchEfiVariables = false;
    boot.initrd.systemd.repart.enable = true;
    systemd.repart.partitions."10-root".Type = "root";

    fileSystems."/" = {
      device = "/dev/disk/by-partlabel/penixos-root";
      fsType = "ext4";
      autoResize = true;
    };
    fileSystems."/boot" = {
      device = "/dev/disk/by-partlabel/penixos-esp";
      fsType = "vfat";
      options = [ "umask=0077" ];
    };

    hardware.enableAllHardware = true;

    image.repart = {
      enable = true;
      name = "penixos";
      partitions = {
        "00-esp" = {
          contents = {
            "/EFI/BOOT/BOOT${lib.toUpper efiArch}.EFI".source =
              "${config.systemd.package}/lib/systemd/boot/efi/systemd-boot${efiArch}.efi";
            "/EFI/Linux/${config.system.boot.loader.ukiFile}".source =
              "${config.system.build.uki}/${config.system.boot.loader.ukiFile}";
          };
          repartConfig = {
            Type = "esp";
            Format = "vfat";
            Label = "penixos-esp";
            SizeMinBytes = "512M";
          };
        };
        "10-root" = {
          storePaths = [ toplevel ];
          contents."/nix-path-registration".source = "${registration}/registration";
          repartConfig = {
            Type = "root";
            Format = "ext4";
            Label = "penixos-root";
            Minimize = "guess";
          };
        };
      };
    };

    systemd.services.penixos-first-boot = {
      description = "Register the PenixOS image in the Nix store and create its configuration repository";
      wantedBy = [ "multi-user.target" ];
      before = [
        "nix-daemon.service"
        "greetd.service"
      ];
      unitConfig.ConditionPathExists = "/nix-path-registration";
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
      };
      path = [
        config.nix.package
        pkgs.coreutils
        pkgs.git
      ];
      script = ''
        nix-store --load-db < /nix-path-registration
        touch /etc/NIXOS
        nix-env -p /nix/var/nix/profiles/system --set /run/current-system
      ''
      + lib.optionalString (cfg.configTemplate != null) ''
        if [ ! -e ${dir}/flake.nix ]; then
          mkdir -p ${dir}
          cp -r --no-preserve=mode ${cfg.configTemplate}/. ${dir}/
          git -C ${dir} init -q -b main
          git -C ${dir} -c safe.directory=${dir} add -A
          git -C ${dir} -c safe.directory=${dir} -c user.name=PenixOS -c user.email=penixos@localhost commit -q -m "Initial PenixOS configuration"
          chown -R ${config.penixos.user}:users ${dir}
        fi
      ''
      + ''
        rm -f /nix-path-registration
      '';
    };
  };
}
