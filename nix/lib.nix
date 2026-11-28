{ lib, nixpkgs }:
let
  isData =
    value:
    if lib.isFunction value then
      false
    else if lib.isAttrs value then
      lib.all isData (lib.attrValues value)
    else if lib.isList value then
      lib.all isData value
    else
      true;

  sharedPkgs =
    {
      nixpkgs ? self.nixpkgs,
      system,
      config ? { },
      overlays ? [ ],
    }:
    let
      share = builtins.penixShare or (_: value: value);
      identity = builtins.penixIdentity or (_: null);
      overlayNames = map identity overlays;
      pkgs = import nixpkgs { inherit system config overlays; };
    in
    if isData config && lib.all (name: name != null) overlayNames then
      share "nixpkgs:${nixpkgs.outPath}:${system}:${builtins.toJSON config}:${lib.concatStringsSep "," overlayNames}" pkgs
    else
      pkgs;

  nixosSystem =
    {
      nixpkgs ? self.nixpkgs,
      system,
      modules,
      config ? { },
      overlays ? [ ],
      specialArgs ? { },
    }:
    nixpkgs.lib.nixosSystem {
      inherit specialArgs;
      modules = [
        {
          nixpkgs.pkgs = sharedPkgs {
            inherit
              nixpkgs
              system
              config
              overlays
              ;
          };
        }
      ]
      ++ modules;
    };

  darwinSystem =
    {
      nix-darwin,
      nixpkgs ? self.nixpkgs,
      system,
      modules,
      config ? { },
      overlays ? [ ],
      specialArgs ? { },
    }:
    nix-darwin.lib.darwinSystem {
      inherit specialArgs;
      modules = [
        {
          nixpkgs.pkgs = sharedPkgs {
            inherit
              nixpkgs
              system
              config
              overlays
              ;
          };
        }
      ]
      ++ modules;
    };

  self = {
    inherit
      nixpkgs
      sharedPkgs
      nixosSystem
      darwinSystem
      ;
  };
in
{
  inherit sharedPkgs nixosSystem darwinSystem;
}
