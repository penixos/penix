{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.penixos;
in
{
  options.penixos = {
    user = mkOption {
      type = types.str;
      default = "penix";
      description = "Name of the single desktop user, logged in automatically into Hyprland.";
    };
    terminal = mkOption {
      type = types.package;
      default = pkgs.foot;
      defaultText = lib.literalExpression "pkgs.foot";
      description = "The desktop's terminal.";
    };
  };

  config = {
    programs.hyprland.enable = true;
    services.greetd = {
      enable = true;
      settings.default_session = {
        command = "${lib.getExe config.programs.hyprland.package}";
        user = cfg.user;
      };
    };
    services.pipewire = {
      enable = true;
      pulse.enable = true;
    };
    networking.networkmanager.enable = true;
    fonts.packages = [ pkgs.dejavu_fonts ];
    environment.systemPackages = [
      cfg.terminal
      pkgs.git
    ];
    users.users.${cfg.user} = {
      isNormalUser = true;
      extraGroups = [
        "wheel"
        "networkmanager"
      ];
    };
  };
}
