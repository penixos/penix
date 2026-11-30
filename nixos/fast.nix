{
  config,
  lib,
  pkgs,
  ...
}:
let
  switchPatch = ../pnixos/patches/switch-skip-unchanged-user-units.patch;

  switchToConfiguration = pkgs.switch-to-configuration-ng.overrideAttrs (old: {
    postPatch = (old.postPatch or "") + ''
      if patch -p1 --dry-run --silent < ${switchPatch} > /dev/null; then
        patch -p1 < ${switchPatch}
      else
        echo "pnix: switch-skip-unchanged-user-units.patch does not apply to this switch-to-configuration-ng; building it unchanged, so user managers switch on every switch" >&2
      fi
    '';
  });
in
{
  imports = [
    ../pnixos/modules/units.nix
    ./etc.nix
    ./share-pkgs.nix
  ];

  options.pnixos.skipUnchangedUserSwitch = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "Let switch-to-configuration leave user managers alone when nothing they run from the system changed: user units and generators, user manager configuration, user tmpfiles rules and systemd. A user whose previous switch did not finish still switches.";
  };

  config.system.activatableSystemBuilderCommands = lib.mkIf config.pnixos.skipUnchangedUserSwitch (
    lib.mkAfter ''
      ln -sfn ${lib.getExe switchToConfiguration} $out/bin/.switch-to-configuration-wrapped
    ''
  );
}
