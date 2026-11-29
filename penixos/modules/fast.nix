{ lib, ... }:
let
  fast = lib.mkOverride 900;
in
{
  imports = [ ../../nixos/fast.nix ];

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
