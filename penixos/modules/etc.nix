{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;

  entries = lib.filter (f: f.enable) (lib.attrValues config.environment.etc);

  fields = entry: [
    "entry"
    "${entry.source}"
    entry.target
    entry.mode
    entry.user
    entry.group
  ];

  plain = field: !(lib.hasInfix "\t" field || lib.hasInfix "\n" field);

  penix-etc = pkgs.runCommandCC "penix-etc" { nativeBuildInputs = [ pkgs.buildPackages.rustc ]; } ''
    mkdir -p $out/bin
    rustc --edition 2024 -C opt-level=2 -o $out/bin/penix-etc ${../../src/penix-etc/main.rs}
  '';

  etc =
    derivation {
      name = "etc";
      inherit (pkgs.stdenv.hostPlatform) system;
      builder = "${penix-etc}/bin/penix-etc";
      spec = lib.concatMapStrings (entry: lib.concatStringsSep "\t" (fields entry) + "\n") entries;
      passAsFile = [ "spec" ];
      preferLocalBuild = true;
      allowSubstitutes = false;
    }
    // {
      targets = map (x: x.target) entries;
    };
in
{
  options.penixos.compiledEtc = mkOption {
    type = types.bool;
    default = true;
    description = "Build /etc's tree with penix-etc, one process, instead of nixpkgs' shell script, which starts several processes per entry. The tree is the same.";
  };

  config.system.build.etc = lib.mkIf (
    config.penixos.compiledEtc && lib.all (entry: lib.all plain (fields entry)) entries
  ) (lib.mkForce etc);
}
