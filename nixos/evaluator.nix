{ penixPackages }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib)
    mkEnableOption
    mkOption
    mkIf
    types
    ;
  cfg = config.services.penix-evald;
  package = penixPackages.${pkgs.stdenv.hostPlatform.system}.penix-evald;
  unit = user: "penix-evald-${user}";

  instance = types.submodule {
    options = {
      environment = mkOption {
        type = types.attrsOf types.str;
        default = { };
        description = "Environment of this user's evaluator. It must give the evaluator the Nix settings the user's own commands get, such as the same NIX_USER_CONF_FILES contents: an evaluator answers no caller whose settings differ from its own.";
      };
      serviceConfig = mkOption {
        type = types.attrsOf types.unspecified;
        default = { };
        description = "Further systemd settings for this user's evaluator, such as a LoadCredential for the file its NIX_USER_CONF_FILES names.";
      };
    };
  };
in
{
  options.services.penix-evald = {
    enable = mkEnableOption "resident penix evaluators that systemd starts on demand, one per listed user, so commands run by services and CI jobs reach one that is already warm";
    users = mkOption {
      type = types.attrsOf instance;
      default.root = { };
      description = "The users that get an evaluator, listening on /run/penix-evald/<user>.sock.";
    };
    idleExit = mkOption {
      type = types.ints.unsigned;
      default = 120;
      description = "Seconds without requests after which an evaluator exits; systemd starts it again on the next request. Answers are kept on disk, so a fresh evaluator still reuses them.";
    };
    maxResidentMiB = mkOption {
      type = types.nullOr types.ints.positive;
      default = null;
      description = "Resident size above which an evaluator exits once it has answered, instead of holding the memory. Null: an eighth of the machine's memory, between 1 and 4 GiB.";
    };
    memoryMax = mkOption {
      type = types.str;
      default = "6G";
      description = "Hard memory limit of each evaluator (systemd MemoryMax), for one evaluation that grows past maxResidentMiB.";
    };
  };

  config = mkIf cfg.enable {
    systemd.sockets = lib.mapAttrs' (
      user: _:
      lib.nameValuePair (unit user) {
        description = "penix's resident evaluator for ${user}";
        wantedBy = [ "sockets.target" ];
        socketConfig = {
          ListenStream = "/run/penix-evald/${user}.sock";
          SocketUser = user;
          SocketMode = "0600";
          DirectoryMode = "0755";
        };
      }
    ) cfg.users;

    systemd.services = lib.mapAttrs' (
      user: instance:
      lib.nameValuePair (unit user) {
        description = "penix's resident evaluator for ${user}";
        requires = [ "${unit user}.socket" ];
        environment = {
          PENIX_EVALD_IDLE_EXIT = toString cfg.idleExit;
          PENIX_EVALD_CACHE = "/var/cache/penix-evald-${user}";
          HOME = config.users.users.${user}.home or "/var/empty";
        }
        // lib.optionalAttrs (cfg.maxResidentMiB != null) {
          PENIX_EVALD_MAX_RESIDENT_MIB = toString cfg.maxResidentMiB;
        }
        // instance.environment;
        serviceConfig = {
          User = user;
          ExecStart = "${lib.getExe' package "penix-evald"} serve /run/penix-evald/${user}.sock";
          MemoryMax = cfg.memoryMax;
          CacheDirectory = "penix-evald-${user}";
          Restart = "on-failure";
        }
        // instance.serviceConfig;
      }
    ) cfg.users;
  };
}
