{ penixPackages }:
{ lib, pkgs, ... }:
let
  plistEqual = lib.getExe penixPackages.${pkgs.stdenv.hostPlatform.system}.penix-darwin;
in
{
  system.activationScripts.preActivation.text = lib.mkBefore ''
    declare -A __penix_user_attr=()
    __penix_users_loaded=
    __penix_load_users() {
      [ -n "$__penix_users_loaded" ] && return 0
      __penix_users_loaded=1
      __penix_user_attr=()
      local attr name value
      for attr in UniqueID PrimaryGroupID RealName; do
        while read -r name value; do
          [ -n "$name" ] && __penix_user_attr["$name $attr"]=$value
        done < <(command dscl . -list /Users "$attr" 2>/dev/null)
      done
    }
    __penix_forget_users() {
      __penix_users_loaded=
    }

    id() {
      local name=
      if [ "$#" -eq 2 ] && [ "$1" = -u ]; then
        name=$2
      elif [ "$#" -eq 3 ] && [ "$1" = -u ] && [ "$2" = -- ]; then
        name=$3
      fi
      if [ -n "$name" ]; then
        __penix_load_users
        if [ -n "''${__penix_user_attr["$name UniqueID"]-}" ]; then
          printf '%s\n' "''${__penix_user_attr["$name UniqueID"]}"
          return 0
        fi
      fi
      command id "$@"
    }

    dscl() {
      if [ "$#" -eq 5 ] && [ "$1" = . ] && [ "$2" = -create ] && [[ $3 == /Users/* ]] && [[ $4 == UniqueID || $4 == PrimaryGroupID || $4 == RealName ]]; then
        __penix_load_users
        local key="''${3#/Users/} $4"
        if [ "''${__penix_user_attr[$key]+set}" = set ] && [ "''${__penix_user_attr[$key]}" = "$5" ]; then
          return 0
        fi
        command dscl "$@" || return
        __penix_user_attr[$key]=$5
        return 0
      fi
      case "''${2-}" in
        -create | -delete | -append | -merge | -change | -passwd) __penix_forget_users ;;
      esac
      command dscl "$@"
    }

    sysadminctl() {
      __penix_forget_users
      command sysadminctl "$@"
    }

    declare -A __penix_domain_export=()
    __penix_defaults_dir=$(mktemp -d)
    trap 'rm -rf "$__penix_defaults_dir"' EXIT
    launchctl() {
      if [ "$#" -eq 10 ] && [ "$1" = asuser ] && [ "$3" = sudo ] && [ "$5" = -- ] && [ "$6" = defaults ] && [ "$7" = write ]; then
        local slot="$2 $4 $8"
        local file=''${__penix_domain_export[$slot]-}
        if [ -z "$file" ]; then
          file=$(mktemp "$__penix_defaults_dir/domain.XXXXXX")
          if command launchctl asuser "$2" sudo "$4" -- defaults export "$8" - > "$file" 2>/dev/null; then
            __penix_domain_export[$slot]=$file
          else
            file=
          fi
        fi
        if [ -n "$file" ] && ${plistEqual} "$file" "$9" "''${10}"; then
          return 0
        fi
        unset "__penix_domain_export[$slot]"
      fi
      command launchctl "$@"
    }
  '';
}
