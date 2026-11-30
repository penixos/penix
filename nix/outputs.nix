{
  self,
  nixpkgs,
  nix-src,
  ...
}:
let
  inherit (nixpkgs) lib;

  systems = [
    "x86_64-linux"
    "aarch64-linux"
    "aarch64-darwin"
  ];
  forAllSystems = lib.genAttrs systems;

  pkgsFor = forAllSystems (system: import nixpkgs { inherit system; });
  nixFor = forAllSystems (system: import ./nix.nix { inherit lib nix-src system; });

  pnixLib = import ./lib.nix { inherit lib nixpkgs; };

  pnixos = import ../pnixos {
    inherit lib nixpkgs pnixLib;
    pnixSource = self;
    pnixFor = system: {
      nix = tools.${system}.pnix;
      inherit (tools.${system}) pnix-evald;
    };
  };
  tools = forAllSystems (
    system:
    import ./tools.nix {
      inherit self lib nixpkgs;
      pkgs = pkgsFor.${system};
      nix = nixFor.${system};
    }
  );
in
pnixos
// {
  lib = pnixos.lib // {
    inherit (pnixLib) sharedPkgs nixosSystem darwinSystem;
  };

  darwinModules.fast = import ../darwin/fast.nix { pnixPackages = self.packages; };

  nixosModules = pnixos.nixosModules // {
    fast = import ../nixos/fast.nix;
    evaluator = import ../nixos/evaluator.nix { pnixPackages = self.packages; };
  };

  packages = forAllSystems (
    system:
    let
      nix = nixFor.${system};
    in
    {
      default = tools.${system}.pnix;
      inherit (tools.${system}) pnix;
      nix = nix.nix-cli;
      inherit (nix)
        nix-store-c
        nix-expr-c
        nix-flake-c
        nix-fetchers-c
        nix-util-c
        ;
      inherit (tools.${system})
        pnix-evald
        pnix-harness
        pnix-nix
        pnix-darwin
        ;
    }
    // lib.optionalAttrs (lib.hasSuffix "-linux" system) {
      pnixos-image = (pnixos.lib.pnixos.imageSystem system).config.system.build.image;
      pnixos-installer = (pnixos.lib.pnixos.installerSystem system).config.system.build.isoImage;
      inherit (pnixos.lib.pnixos.bare system) image;
      pnixos-on-demand = (pnixos.lib.pnixos.bare system).onDemand;
    }
  );

  apps = forAllSystems (
    system:
    tools.${system}.apps
    // lib.optionalAttrs (system == "x86_64-linux") {
      # nix run .#vm [-- --fresh]: build bare PnixOS here and boot it in QEMU (the host's).
      vm = {
        type = "app";
        program = "${pkgsFor.${system}.writeShellScript "pnixos-vm" ''
          exec ${pkgsFor.${system}.runtimeShell} ${../pnixos/vm.sh} "$@" ${(pnixos.lib.pnixos.bare system).image}
        ''}";
        meta.description = "Build bare PnixOS and boot it in a QEMU/KVM window";
      };
    }
  );

  checks = forAllSystems (
    system:
    tools.${system}.checks
    // lib.optionalAttrs (lib.hasSuffix "-linux" system) (
      pnixos.lib.pnixos.checks system
      // import ./nixos-checks.nix {
        inherit lib nixpkgs system;
        inherit (self.nixosModules) fast;
      }
    )
  );

  devShells = forAllSystems (system: {
    default = tools.${system}.devShell;
  });
}
