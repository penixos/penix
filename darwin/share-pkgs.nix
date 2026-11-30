{
  config,
  options,
  lib,
  ...
}:
let
  opt = options.nixpkgs;
  shared = import ../nix/share-pkgs.nix {
    inherit lib opt;
    cfg = config.nixpkgs;
    source = config.nixpkgs.source;
    legacyOptionsDefined =
      if opt ? system then
        lib.optional (opt.system.highestPrio < (lib.mkDefault { }).priority) opt.system
      else
        [ "not shared: the nixpkgs module has no legacy platform option" ];
  };
in
{
  options.pnixos.sharePackageSet = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "Share the package set this configuration imports with every other configuration that imports the same nixpkgs with the same platform, nixpkgs.config and named overlays, in one evaluation or a resident evaluator. The package set is the same either way; sharing is skipped when the platform is not given by name, nixpkgs.config is not plain data or an overlay has no name.";
  };

  config = lib.mkIf (config.pnixos.sharePackageSet && shared.enable) {
    _module.args.pkgs = lib.mkOverride (
      lib.modules.defaultOverridePriority - 1
    ) shared.pkgs.__splicedPackages;
    nixpkgs.constructedByUs = lib.mkForce true;
  };
}
