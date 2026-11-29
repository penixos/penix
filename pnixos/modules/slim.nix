{ lib, ... }:
let
  slim = lib.mkOverride 900;
in
{
  documentation = {
    enable = slim false;
    nixos.enable = slim false;
    man.enable = slim false;
    info.enable = slim false;
    doc.enable = slim false;
  };

  fonts.enableDefaultPackages = slim false;
  services.speechd.enable = slim false;
  boot.enableContainers = slim false;
  system.disableInstallerTools = slim true;
  programs.command-not-found.enable = slim false;
  environment.defaultPackages = slim [ ];
  nix.channel.enable = slim false;
}
