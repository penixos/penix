{
  config,
  options,
  lib,
  modulesPath,
  ...
}:
let
  opt = options.nixpkgs;
  shared = import ../nix/share-pkgs.nix {
    inherit lib opt;
    cfg = config.nixpkgs;
    source = modulesPath + "/../..";
    legacyOptionsDefined =
      if opt ? localSystem && opt ? crossSystem && opt ? system then
        lib.optional (opt.localSystem.highestPrio < (lib.mkDefault { }).priority) opt.system
        ++ lib.optional (opt.localSystem.highestPrio < (lib.mkOptionDefault { }).priority) opt.localSystem
        ++ lib.optional (opt.crossSystem.highestPrio < (lib.mkOptionDefault { }).priority) opt.crossSystem
      else
        [ "not shared: the nixpkgs module has no legacy platform options" ];
  };
in
{
  options.pnixos.sharePackageSet = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "Share the package set this configuration imports with every other configuration that imports the same nixpkgs with the same platform, nixpkgs.config and named overlays, in one evaluation or a resident evaluator. The package set is the same either way; sharing is skipped when the platform is not given by name, nixpkgs.config is not plain data or an overlay has no name.";
  };

  config._module.args.pkgs = lib.mkIf (config.pnixos.sharePackageSet && shared.enable) (
    lib.mkOverride (lib.modules.defaultOverridePriority - 1) shared.pkgs
  );
}
