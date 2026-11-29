{
  lib,
  nixpkgs,
  penixFor,
  penixSource,
  penixLib,
}:
let
  pkgsFor =
    {
      system,
      unfree ? [ ],
    }:
    penixLib.sharedPkgs {
      inherit nixpkgs system;
      config.allowUnfreePackages = [ "claude-code" ] ++ unfree;
    };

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
        {
          nix.package = lib.mkDefault (penixFor system).nix;
          environment.systemPackages = [ (penixFor system).penix-evald ];
        }
        nixosModules.default
      ]
      ++ modules;
    };

  nixosModules = rec {
    slim = ./modules/slim.nix;
    fast = ./modules/fast.nix;
    desktop = ./modules/desktop.nix;
    claude = ./modules/claude.nix;
    image = ./modules/image.nix;
    installer = ./modules/installer.nix;
    cache = ./modules/cache.nix;
    default = {
      imports = [
        slim
        fast
        desktop
        claude
        cache
      ];
    };
  };

  hostModule = {
    networking.hostName = "penixos";
    system.stateVersion = lib.trivial.release;
  };

  configTemplate =
    system:
    let
      pkgs = pkgsFor { inherit system; };
    in
    pkgs.runCommand "penixos-config"
      {
        flake = ''
          {
            inputs.penix.url = "path:${penixSource}";
            outputs =
              { penix, ... }:
              {
                nixosConfigurations.penixos = penix.lib.penixos.nixosSystem {
                  system = "${system}";
                  modules = [
                    penix.nixosModules.penixos-image
                    ./host.nix
                  ];
                };
              };
          }
        '';
        host = ''
          { ... }:
          {
            networking.hostName = "penixos";
            system.stateVersion = "${lib.trivial.release}";
          }
        '';
        passAsFile = [
          "flake"
          "host"
        ];
      }
      ''
        mkdir $out
        cp $flakePath $out/flake.nix
        cp $hostPath $out/host.nix
      '';

  imageSystem =
    system:
    nixosSystem {
      inherit system;
      modules = [
        nixosModules.image
        hostModule
        { penixos.image.configTemplate = configTemplate system; }
      ];
    };

  installerSystem =
    system:
    nixpkgs.lib.nixosSystem {
      modules = [
        nixpkgs.nixosModules.readOnlyPkgs
        { nixpkgs.pkgs = pkgsFor { inherit system; }; }
        nixosModules.slim
        nixosModules.installer
        { penixos.installer.image = (imageSystem system).config.system.build.image; }
      ];
    };

  checks =
    system:
    let
      pkgs = pkgsFor { inherit system; };
      unitTrees =
        compiled:
        let
          inherit
            (nixosSystem {
              inherit system;
              modules = [
                nixosModules.image
                hostModule
                {
                  penixos.compiledUnits = compiled;
                  penixos.compiledEtc = compiled;
                }
              ];
            })
            config
            ;
        in
        [
          config.environment.etc."systemd/system".source
          config.environment.etc."systemd/user".source
          config.boot.initrd.systemd.contents."/etc/systemd/system".source
          config.system.build.etc
        ];
    in
    {
      penixos-units-equivalence = pkgs.runCommand "penixos-units-equivalence" { } ''
        ${lib.concatStrings (
          lib.zipListsWith (shell: compiled: ''
            diff -r --no-dereference ${shell} ${compiled}
          '') (unitTrees false) (unitTrees true)
        )}
        touch $out
      '';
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
  lib.penixos = {
    inherit
      nixosSystem
      pkgsFor
      imageSystem
      installerSystem
      configTemplate
      checks
      ;
  };

  nixosModules = {
    penixos = nixosModules.default;
    penixos-slim = nixosModules.slim;
    penixos-fast = nixosModules.fast;
    penixos-desktop = nixosModules.desktop;
    penixos-claude = nixosModules.claude;
    penixos-image = nixosModules.image;
    penixos-installer = nixosModules.installer;
    penixos-cache = nixosModules.cache;
  };

  nixosConfigurations = {
    penixos-x86_64 = nixosSystem (example "x86_64-linux");
    penixos-aarch64 = nixosSystem (example "aarch64-linux");
    penixos-image-x86_64 = imageSystem "x86_64-linux";
    penixos-image-aarch64 = imageSystem "aarch64-linux";
    penixos-installer-x86_64 = installerSystem "x86_64-linux";
    penixos-installer-aarch64 = installerSystem "aarch64-linux";
  };
}
