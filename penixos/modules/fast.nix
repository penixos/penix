{ lib, pkgs, ... }:
let
  fast = lib.mkOverride 900;

  switchToConfiguration = pkgs.switch-to-configuration-ng.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ../patches/switch-skip-unchanged-user-units.patch ];
  });
in
{
  imports = [
    ./units.nix
    ./etc.nix
  ];

  system.activatableSystemBuilderCommands = lib.mkAfter ''
    ln -sfn ${lib.getExe switchToConfiguration} $out/bin/.switch-to-configuration-wrapped
  '';

  system.etc.overlay.enable = fast true;
  services.userborn.enable = fast true;
  system.nixos-init.enable = fast true;
  system.tools.nixos-generate-config.enable = fast false;

  networking.nftables.enable = fast true;
  systemd.services.NetworkManager-wait-online.enable = fast false;
  users.manageLingering = fast false;

  boot.bcache.enable = fast false;
  boot.kexec.enable = fast false;
  services.lvm.resizeHelper.enable = fast false;
  boot.loader.timeout = fast 0;
}
