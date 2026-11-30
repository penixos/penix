{ pnixPackages }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  plistEqual = lib.getExe pnixPackages.${pkgs.stdenv.hostPlatform.system}.pnix-darwin;

  scripts = config.system.activationScripts;
  linesOf = name: lib.splitString "\n" (scripts.${name}.text or "");
  matching = pattern: lines: lib.filter (line: builtins.match pattern line != null) lines;

  userDefaults = matching ".*defaults write .*" (linesOf "userDefaults");
  recognizedDefaults = matching "launchctl asuser \"\\$\\(id -u -- [^)]+\\)\" sudo --user=[^ ]+ -- defaults write .*" userDefaults;

  userAttributes = matching " *dscl \\. -create [^ ]*/Users/.* (UniqueID|PrimaryGroupID|RealName) .*" (
    linesOf "users"
  );
  userLookups = matching ".*\\$\\(id -u [^ ]+ 2> /dev/null\\).*" (linesOf "users");
in
{
  imports = [
    ./share-pkgs.nix
    ./local-build.nix
    ./shellcheck.nix
  ];

  warnings =
    lib.optional (userDefaults != [ ] && recognizedDefaults == [ ])
      "pnix: darwinModules.fast no longer recognizes nix-darwin's user defaults commands; they run as usual, without the shortcut."
    ++
      lib.optional
        (
          lib.hasInfix "dscl . -create" (scripts.users.text or "")
          && userAttributes == [ ]
          && userLookups == [ ]
        )
        "pnix: darwinModules.fast no longer recognizes nix-darwin's user account commands; they run as usual, without the shortcut.";

  system.activationScripts.preActivation.text = lib.mkBefore ''
    declare -A __pnix_user_attr=()
    __pnix_reload_users() {
      __pnix_user_attr=()
      local attr name value
      for attr in UniqueID PrimaryGroupID RealName; do
        while read -r name value; do
          [ -n "$name" ] && __pnix_user_attr["$name $attr"]=$value
        done < <(command dscl . -list /Users "$attr" 2>/dev/null)
      done
      return 0
    }
    __pnix_reload_users

    id() {
      local name=
      if [ "$#" -eq 2 ] && [ "$1" = -u ]; then
        name=$2
      elif [ "$#" -eq 3 ] && [ "$1" = -u ] && [ "$2" = -- ]; then
        name=$3
      fi
      if [ -n "$name" ]; then
        if [ -n "''${__pnix_user_attr["$name UniqueID"]-}" ]; then
          printf '%s\n' "''${__pnix_user_attr["$name UniqueID"]}"
          return 0
        fi
      fi
      command id "$@"
    }

    dscl() {
      if [ "$#" -eq 5 ] && [ "$1" = . ] && [ "$2" = -create ] && [[ $3 == /Users/* ]] && [[ $4 == UniqueID || $4 == PrimaryGroupID || $4 == RealName ]]; then
        local key="''${3#/Users/} $4"
        if [ "''${__pnix_user_attr[$key]+set}" = set ] && [ "''${__pnix_user_attr[$key]}" = "$5" ]; then
          return 0
        fi
      fi
      local status=0
      command dscl "$@" || status=$?
      case "''${2-}" in
        -create | -delete | -append | -merge | -change | -passwd) __pnix_reload_users ;;
      esac
      return "$status"
    }

    sysadminctl() {
      local status=0
      command sysadminctl "$@" || status=$?
      __pnix_reload_users
      return "$status"
    }

    declare -A __pnix_domain_export=()
    __pnix_defaults_dir=$(mktemp -d)
    trap 'rm -rf "$__pnix_defaults_dir"' EXIT
    launchctl() {
      if [ "$#" -eq 10 ] && [ "$1" = asuser ] && [ "$3" = sudo ] && [ "$5" = -- ] && [ "$6" = defaults ] && [ "$7" = write ]; then
        local slot="$2 $4 $8"
        local file=''${__pnix_domain_export[$slot]-}
        if [ -z "$file" ]; then
          file=$(mktemp "$__pnix_defaults_dir/domain.XXXXXX")
          if command launchctl asuser "$2" sudo "$4" -- defaults export "$8" - > "$file" 2>/dev/null; then
            __pnix_domain_export[$slot]=$file
          else
            file=
          fi
        fi
        if [ -n "$file" ] && ${plistEqual} "$file" "$9" "''${10}"; then
          return 0
        fi
        unset "__pnix_domain_export[$slot]"
      fi
      command launchctl "$@"
    }
  '';
}
