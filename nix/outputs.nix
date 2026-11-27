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

  penixos = import ../penixos {
    inherit lib nixpkgs;
    penixSource = self;
    penixFor = system: {
      nix = nixFor.${system}.nix-cli;
      inherit (tools.${system}) penix-evald;
    };
  };
  tools = forAllSystems (
    system:
    import ./tools.nix {
      inherit lib nixpkgs;
      pkgs = pkgsFor.${system};
      nix = nixFor.${system};
    }
  );
in
penixos
// {
  packages = forAllSystems (
    system:
    let
      nix = nixFor.${system};
    in
    {
      default = nix.nix-cli;
      nix = nix.nix-cli;
      inherit (nix)
        nix-store-c
        nix-expr-c
        nix-flake-c
        nix-fetchers-c
        nix-util-c
        ;
      inherit (tools.${system}) penix-evald penix-harness;
    }
    // lib.optionalAttrs (lib.hasSuffix "-linux" system) {
      penixos-image = (penixos.lib.penixos.imageSystem system).config.system.build.image;
      penixos-installer = (penixos.lib.penixos.installerSystem system).config.system.build.isoImage;
    }
  );

  apps = forAllSystems (system: tools.${system}.apps);

  checks = forAllSystems (system: tools.${system}.checks);

  devShells = forAllSystems (system: {
    default = tools.${system}.devShell;
  });
}
