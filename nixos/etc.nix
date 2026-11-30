{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;

  entries = lib.filter (f: f.enable) (lib.attrValues config.environment.etc);

  field = value: "${toString (lib.stringLength value)}:${value}";

  fields = entry: [
    "${entry.source}"
    entry.target
    entry.mode
    entry.user
    entry.group
  ];

  pnix-etc = pkgs.runCommandCC "pnix-etc" { nativeBuildInputs = [ pkgs.buildPackages.rustc ]; } ''
    mkdir -p $out/bin
    rustc --edition 2024 -C opt-level=2 -o $out/bin/pnix-etc ${../src/pnix-etc/main.rs}
  '';

  etc =
    derivation {
      name = "etc";
      inherit (pkgs.stdenv.hostPlatform) system;
      builder = "${pnix-etc}/bin/pnix-etc";
      spec = lib.concatMapStrings (entry: lib.concatMapStrings field (fields entry)) entries;
      passAsFile = [ "spec" ];
      preferLocalBuild = true;
      allowSubstitutes = false;
    }
    // rec {
      targets = map (x: x.target) entries;
      passthru = { inherit targets; };
    };
in
{
  options.pnixos.compiledEtc = mkOption {
    type = types.bool;
    default = true;
    description = "Build /etc's tree with pnix-etc, one process, instead of nixpkgs' shell script, which starts several processes per entry. The tree is the same.";
  };

  config.system.build.etc = lib.mkIf config.pnixos.compiledEtc (lib.mkForce etc);
}
