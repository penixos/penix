{
  config,
  lib,
  pkgs,
  modulesPath,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.systemd;

  upstreamUtils = import (modulesPath + "/../lib/utils.nix") { inherit lib config pkgs; };

  penix-units =
    pkgs.runCommandCC "penix-units" { nativeBuildInputs = [ pkgs.buildPackages.rustc ]; }
      ''
        mkdir -p $out/bin
        rustc --edition 2024 -C opt-level=2 -o $out/bin/penix-units ${../../src/penix-units/main.rs}
      '';

  record = fields: lib.concatStringsSep "\t" fields + "\n";

  generateUnits =
    {
      allowCollisions ? true,
      type,
      units,
      upstreamUnits,
      upstreamWants,
      packages ? cfg.packages,
      package ? cfg.package,
    }:
    let
      typeDir =
        {
          system = "system";
          initrd = "system";
          user = "user";
          nspawn = "nspawn";
        }
        .${type};
      upstream = "${package}/example/systemd/${typeDir}";
      unitsWhere =
        predicate: lib.mapAttrsToList (_: unit: unit.unit) (lib.filterAttrs (_: predicate) units);
      dependencies =
        suffix: attribute:
        lib.concatLists (
          lib.mapAttrsToList (
            name: unit:
            map (
              other:
              record [
                "dep"
                suffix
                name
                other
              ]
            ) (unit.${attribute} or [ ])
          ) units
        );
      spec = lib.concatStrings (
        [
          (record [
            "typedir"
            typeDir
          ])
        ]
        ++ lib.optional (!allowCollisions) (record [
          "collisions"
          "deny"
        ])
        ++ map (
          unit:
          record [
            "upstream"
            "${upstream}/${unit}"
          ]
        ) upstreamUnits
        ++ map (
          wants:
          record [
            "wants"
            "${upstream}/${wants}"
          ]
        ) upstreamWants
        ++ [ (record ([ "packages" ] ++ map toString packages)) ]
        ++ map (
          unit:
          record [
            "detect"
            "${unit}"
          ]
        ) (unitsWhere (unit: (unit.overrideStrategy or "asDropinIfExists") == "asDropinIfExists"))
        ++ map (
          unit:
          record [
            "dropin"
            "${unit}"
          ]
        ) (unitsWhere (unit: (unit.overrideStrategy or null) == "asDropin"))
        ++ lib.concatLists (
          lib.mapAttrsToList (
            name: unit:
            map (
              alias:
              record [
                "alias"
                name
                alias
              ]
            ) (unit.aliases or [ ])
          ) units
        )
        ++ dependencies "wants" "wantedBy"
        ++ dependencies "upholds" "upheldBy"
        ++ dependencies "requires" "requiredBy"
        ++ lib.optionals (type == "system") [
          (record [
            "link"
            cfg.defaultUnit
            "default.target"
          ])
          (record [
            "link"
            cfg.ctrlAltDelUnit
            "ctrl-alt-del.target"
          ])
          (record [
            "link"
            "../remote-fs.target"
            "multi-user.target.wants/remote-fs.target"
          ])
        ]
      );
    in
    derivation {
      name = "${type}-units";
      inherit (pkgs.stdenv.hostPlatform) system;
      builder = "${penix-units}/bin/penix-units";
      inherit spec;
      passAsFile = [ "spec" ];
      preferLocalBuild = true;
      allowSubstitutes = false;
    };
in
{
  options.penixos.compiledUnits = mkOption {
    type = types.bool;
    default = true;
    description = "Build systemd unit directories with penix-units, one process, instead of nixpkgs' shell script, which starts a process per symlink.";
  };

  config._module.args.utils = lib.mkIf config.penixos.compiledUnits (
    lib.mkForce (
      upstreamUtils
      // {
        systemdUtils = upstreamUtils.systemdUtils // {
          lib = upstreamUtils.systemdUtils.lib // {
            inherit generateUnits;
          };
        };
      }
    )
  );
}
