{
  config,
  lib,
  pkgs,
  ...
}:
let
  switchToConfiguration = pkgs.switch-to-configuration-ng.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ../pnixos/patches/switch-skip-unchanged-user-units.patch ];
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
