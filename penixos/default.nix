{
  lib,
  nixpkgs,
}:
let
  pkgsFor =
    {
      system,
      unfree ? [ ],
    }:
    let
      config.allowUnfreePackages = [ "claude-code" ] ++ unfree;
      share = builtins.penixShare or (_: value: value);
    in
    share "nixpkgs:${nixpkgs.outPath}:${system}:${builtins.toJSON config}" (
      import nixpkgs { inherit system config; }
    );

  nixosSystem =
    {
      system,
      modules,
      unfree ? [ ],
    }:
    nixpkgs.lib.nixosSystem {
      modules = [
        nixpkgs.nixosModules.readOnlyPkgs
        { nixpkgs.pkgs = pkgsFor { inherit system unfree; }; }
        nixosModules.default
      ]
      ++ modules;
    };

  nixosModules = rec {
    slim = ./modules/slim.nix;
    fast = ./modules/fast.nix;
    desktop = ./modules/desktop.nix;
    default = {
      imports = [
        slim
        fast
        desktop
      ];
    };
  };

  example = system: {
    inherit system;
    modules = [
      {
        boot.loader.systemd-boot.enable = true;
        boot.loader.efi.canTouchEfiVariables = true;
        fileSystems."/" = {
          device = "/dev/disk/by-label/penixos";
          fsType = "ext4";
        };
        fileSystems."/boot" = {
          device = "/dev/disk/by-label/BOOT";
          fsType = "vfat";
        };
        system.stateVersion = lib.trivial.release;
      }
    ];
  };
in
{
  lib.penixos = { inherit nixosSystem pkgsFor; };

  nixosModules = {
    penixos = nixosModules.default;
    penixos-slim = nixosModules.slim;
    penixos-fast = nixosModules.fast;
    penixos-desktop = nixosModules.desktop;
  };

  nixosConfigurations = {
    penixos-x86_64 = nixosSystem (example "x86_64-linux");
    penixos-aarch64 = nixosSystem (example "aarch64-linux");
  };
}
