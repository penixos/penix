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

  penixLib = import ./lib.nix { inherit lib nixpkgs; };

  penixos = import ../penixos {
    inherit lib nixpkgs penixLib;
    penixSource = self;
    penixFor = system: {
      nix = tools.${system}.penix;
      inherit (tools.${system}) penix-evald;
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
penixos
// {
  lib = penixos.lib // {
    inherit (penixLib) sharedPkgs nixosSystem darwinSystem;
  };

  darwinModules.fast = import ../darwin/fast.nix { penixPackages = self.packages; };

  nixosModules = penixos.nixosModules // {
    fast = import ../nixos/fast.nix;
    evaluator = import ../nixos/evaluator.nix { penixPackages = self.packages; };
  };

  packages = forAllSystems (
    system:
    let
      nix = nixFor.${system};
    in
    {
      default = tools.${system}.penix;
      inherit (tools.${system}) penix;
      nix = nix.nix-cli;
      inherit (nix)
        nix-store-c
        nix-expr-c
        nix-flake-c
        nix-fetchers-c
        nix-util-c
        ;
      inherit (tools.${system})
        penix-evald
        penix-harness
        penix-nix
        penix-darwin
        ;
    }
    // lib.optionalAttrs (lib.hasSuffix "-linux" system) {
      penixos-image = (penixos.lib.penixos.imageSystem system).config.system.build.image;
      penixos-installer = (penixos.lib.penixos.installerSystem system).config.system.build.isoImage;
      inherit (penixos.lib.penixos.bare system) image;
      penixos-on-demand = (penixos.lib.penixos.bare system).onDemand;
    }
  );

  apps = forAllSystems (
    system:
    tools.${system}.apps
    // lib.optionalAttrs (system == "x86_64-linux") {
      # nix run .#vm [-- --fresh]: build bare PenixOS here and boot it in QEMU (the host's).
      vm = {
        type = "app";
        program = "${pkgsFor.${system}.writeShellScript "penixos-vm" ''
          exec ${pkgsFor.${system}.runtimeShell} ${../penixos/vm.sh} "$@" ${(penixos.lib.penixos.bare system).image}
        ''}";
        meta.description = "Build bare PenixOS and boot it in a QEMU/KVM window";
      };
    }
  );

  checks = forAllSystems (
    system:
    tools.${system}.checks
    // lib.optionalAttrs (lib.hasSuffix "-linux" system) (penixos.lib.penixos.checks system)
  );

  devShells = forAllSystems (system: {
    default = tools.${system}.devShell;
  });
}
