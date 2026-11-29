{ config, lib, ... }:
let
  inherit (lib) mkOption types;
  cache = import ../../nix/cache.nix;
  cfg = config.pnixos.cache;
in
{
  options.pnixos.cache = {
    url = mkOption {
      type = types.nullOr types.str;
      default = cache.url;
      description = "URL of pnix's binary cache, which serves pnix's Nix and the packages only PnixOS builds. With it, PnixOS fetches them instead of compiling them; null turns the cache off.";
    };
    publicKey = mkOption {
      type = types.str;
      default = cache.publicKey;
      description = "Public key the cache's paths are signed with.";
    };
  };

  config = lib.mkIf (cfg.url != null) {
    nix.settings = {
      extra-substituters = [ cfg.url ];
      extra-trusted-public-keys = [ cfg.publicKey ];
    };
  };
}
