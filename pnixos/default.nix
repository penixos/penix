{
  lib,
  nixpkgs,
  pnixFor,
  pnixSource,
  pnixLib,
}:
let
  pkgsFor =
    {
      system,
      unfree ? [ ],
    }:
    pnixLib.sharedPkgs {
      inherit nixpkgs system;
      config.allowUnfreePackages = unfree;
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
          nix.package = lib.mkDefault (pnixFor system).nix;
          environment.systemPackages = [ (pnixFor system).pnix-evald ];
        }
        nixosModules.default
      ]
      ++ modules;
    };

  nixosModules = rec {
    slim = ./modules/slim.nix;
    fast = ./modules/fast.nix;
    desktop = ./modules/desktop.nix;
    image = ./modules/image.nix;
    installer = ./modules/installer.nix;
    cache = ./modules/cache.nix;
    default = {
      imports = [
        slim
        fast
        desktop
        cache
      ];
    };
  };

  hostModule = {
    networking.hostName = "pnixos";
    system.stateVersion = lib.trivial.release;
  };

  configTemplate =
    system:
    let
      pkgs = pkgsFor { inherit system; };
    in
    pkgs.runCommand "pnixos-config"
      {
        flake = ''
          {
            inputs.pnix.url = "path:${pnixSource}";
            outputs =
              { pnix, ... }:
              {
                nixosConfigurations.pnixos = pnix.lib.pnixos.nixosSystem {
                  system = "${system}";
                  modules = [
                    pnix.nixosModules.pnixos-image
                    ./host.nix
                  ];
                };
              };
          }
        '';
        host = ''
          { ... }:
          {
            networking.hostName = "pnixos";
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
        { pnixos.image.configTemplate = configTemplate system; }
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
        { pnixos.installer.image = (imageSystem system).config.system.build.image; }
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
                { pnixos.compiledUnits = compiled; }
              ];
            })
            config
            ;
        in
        [
          config.environment.etc."systemd/system".source
          config.environment.etc."systemd/user".source
          config.boot.initrd.systemd.contents."/etc/systemd/system".source
        ];
    in
    {
      pnixos-units-equivalence = pkgs.runCommand "pnixos-units-equivalence" { } ''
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
          device = "/dev/disk/by-label/pnixos";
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

  bare =
    system:
    let
      pkgs = pkgsFor { inherit system; };
    in
    import ./bare { inherit lib pkgs; } (import ./bare/desktop.nix pkgs);
in
{
  lib.pnixos = {
    inherit
      nixosSystem
      pkgsFor
      imageSystem
      installerSystem
      configTemplate
      checks
      bare
      ;
  };

  nixosModules = {
    pnixos = nixosModules.default;
    pnixos-slim = nixosModules.slim;
    pnixos-fast = nixosModules.fast;
    pnixos-desktop = nixosModules.desktop;
    pnixos-image = nixosModules.image;
    pnixos-installer = nixosModules.installer;
    pnixos-cache = nixosModules.cache;
  };

  nixosConfigurations = {
    pnixos-x86_64 = nixosSystem (example "x86_64-linux");
    pnixos-aarch64 = nixosSystem (example "aarch64-linux");
    pnixos-image-x86_64 = imageSystem "x86_64-linux";
    pnixos-image-aarch64 = imageSystem "aarch64-linux";
    pnixos-installer-x86_64 = installerSystem "x86_64-linux";
    pnixos-installer-aarch64 = installerSystem "aarch64-linux";
  };
}
