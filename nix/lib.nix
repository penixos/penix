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
      pkgs = import nixpkgs { inherit system config overlays; };
    in
    if overlays == [ ] && isData config then
      share "nixpkgs:${nixpkgs.outPath}:${system}:${builtins.toJSON config}" pkgs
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

  self = {
    inherit nixpkgs sharedPkgs nixosSystem;
  };
in
{
  inherit sharedPkgs nixosSystem;
}
