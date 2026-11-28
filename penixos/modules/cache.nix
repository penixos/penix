{ config, lib, ... }:
let
  inherit (lib) mkOption types;
  cache = import ../../nix/cache.nix;
  cfg = config.penixos.cache;
in
{
  options.penixos.cache = {
    url = mkOption {
      type = types.nullOr types.str;
      default = cache.url;
      description = "URL of penix's binary cache, which serves penix's Nix and the packages only PenixOS builds. Null until the cache is published; then PenixOS fetches them instead of compiling them.";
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
