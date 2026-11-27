{
  config,
  lib,
  ...
}:
let
  inherit (lib) mkOption mkIf types;
  cfg = config.penixos.claude;
  dir = cfg.configDirectory;
in
{
  options.penixos.claude = {
    configDirectory = mkOption {
      type = types.str;
      default = "/etc/penixos";
      description = "Git repository holding this system's configuration flake. Claude Code starts here, edits it and rebuilds from it.";
    };
    passwordlessRebuild = mkOption {
      type = types.bool;
      default = true;
      description = "Let the desktop user run `sudo penixos-rebuild` without a password, so Claude Code can apply its changes. This gives that user root-equivalent power over the system.";
    };
  };

  config = {
    security.sudo.extraRules = mkIf cfg.passwordlessRebuild [
      {
        users = [ config.penixos.user ];
        commands = [
          {
            command = "/run/current-system/sw/bin/penixos-rebuild";
            options = [ "NOPASSWD" ];
          }
        ];
      }
    ];

    environment.etc."claude-code/managed-settings.json".text = builtins.toJSON {
      permissions.allow = [
        "Read(/${dir}/**)"
        "Edit(/${dir}/**)"
        "Bash(sudo penixos-rebuild *)"
        "Bash(git status *)"
        "Bash(git diff *)"
        "Bash(git log *)"
        "Bash(git add *)"
        "Bash(git commit *)"
        "Bash(nix eval *)"
        "Bash(nix flake *)"
      ];
    };

    environment.etc."claude-code/CLAUDE.md".text = ''
      # This machine runs PenixOS

      PenixOS is a minimal NixOS built on penix (a faster Nix). Everything about
      the system is declared in the flake at `${dir}`, a git repository you may
      edit. Never edit files under `/etc` or `/nix/store` directly: the next
      rebuild replaces them.

      - `${dir}/host.nix` is this machine's configuration. Put changes there,
        as NixOS options (`services.*`, `environment.systemPackages`, ...).
      - `${dir}/flake.nix` pins penix and builds `nixosConfigurations.<hostname>`.

      To apply a change:

      1. `sudo penixos-rebuild test` builds it and activates it until the next
         boot. Check that it works.
      2. `sudo penixos-rebuild switch` keeps it: it becomes the boot default.
      3. `git -C ${dir} add -A && git -C ${dir} commit -m "<what changed>"`.

      If something breaks, `sudo penixos-rebuild rollback` returns to the
      previous generation; every older one is also in the boot menu.

      Option documentation is not installed. Inspect an option with
      `nix eval ${dir}#nixosConfigurations.$(hostname).options.<path>.description`,
      and its current value with `...config.<path>`.
    '';

    systemd.tmpfiles.rules = [ "d ${dir} 0755 ${config.penixos.user} users -" ];
  };
}
