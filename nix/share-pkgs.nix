{
  lib,
  cfg,
  opt,
  source,
  legacyOptionsDefined,
}:
let
  hasBuildPlatform = opt.buildPlatform.highestPrio < (lib.mkOptionDefault { }).priority;
  hasPlatform = opt.hostPlatform.isDefined || hasBuildPlatform;

  isCross = cfg.buildPlatform != cfg.hostPlatform;
  systemArgs =
    if isCross then
      {
        localSystem = cfg.buildPlatform;
        crossSystem = cfg.hostPlatform;
      }
    else
      { localSystem = cfg.hostPlatform; };

  pkgs = import source ({ inherit (cfg) config overlays; } // systemArgs);

  platformName =
    option:
    let
      names = lib.unique option.definitions;
    in
    if names != [ ] && lib.all lib.isString names && lib.length names == 1 then
      lib.head names
    else
      throw "not shared: the platform is not given by name";

  identity = builtins.pnixIdentity or (_: null);
  overlayNames = map (
    overlay:
    let
      name = identity overlay;
    in
    if name == null then throw "not shared: an overlay without a name" else name
  ) cfg.overlays;

  key = builtins.unsafeDiscardStringContext (
    builtins.toJSON {
      source = toString source;
      host = platformName opt.hostPlatform;
      build = if hasBuildPlatform then platformName opt.buildPlatform else null;
      inherit (cfg) config;
      overlays = overlayNames;
    }
  );
in
{
  enable =
    builtins ? pnixShare
    && lib.all (name: opt ? ${name}) [
      "pkgs"
      "hostPlatform"
      "buildPlatform"
      "config"
      "overlays"
    ]
    && !opt.pkgs.isDefined
    && opt.hostPlatform.isDefined
    && hasPlatform
    && legacyOptionsDefined == [ ];

  pkgs = builtins.pnixShare "nixpkgs:${key}" pkgs;
}
