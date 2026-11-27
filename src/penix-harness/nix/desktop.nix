{ lib, pkgs, ... }:
{
  boot.loader.systemd-boot.enable = true;
  boot.loader.efi.canTouchEfiVariables = true;
  fileSystems."/" = {
    device = "/dev/disk/by-label/root";
    fsType = "ext4";
  };
  fileSystems."/boot" = {
    device = "/dev/disk/by-label/boot";
    fsType = "vfat";
  };
  networking.networkmanager.enable = true;
  programs.hyprland.enable = true;
  services.pipewire = {
    enable = true;
    pulse.enable = true;
  };
  services.greetd = {
    enable = true;
    settings.default_session.command = "Hyprland";
  };
  nixpkgs.config.allowUnfreePredicate = package: lib.getName package == "claude-code";
  environment.systemPackages = [
    pkgs.claude-code
    pkgs.foot
  ];
  users.users.bench.isNormalUser = true;
  system.stateVersion = lib.trivial.release;
}
