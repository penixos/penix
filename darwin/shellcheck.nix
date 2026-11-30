{
  config,
  options,
  lib,
  pkgs,
  ...
}:
let
  placeholderPrefix = "/nix/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-";
  storePrefix = "/nix/store/[0-9a-df-np-sv-z]{32}-";

  normalize =
    text:
    lib.concatMapStrings (part: if lib.isList part then placeholderPrefix else part) (
      builtins.split storePrefix (builtins.unsafeDiscardStringContext text)
    );

  activate =
    builtins.replaceStrings
      [ "@out@" ]
      [ "${placeholderPrefix}darwin-system-${config.system.darwinLabel}" ]
      (normalize config.system.activationScripts.script.text);

  checked =
    pkgs.runCommand "darwin-activation-shellcheck"
      {
        nativeBuildInputs = [ pkgs.shellcheck ];
        inherit activate;
        passAsFile = [ "activate" ];
        preferLocalBuild = true;
      }
      ''
        { cat "$activatePath"; echo; } > activate
        shellcheck --exclude=SC2016,SC1112 activate
        cp activate $out
      '';

  shellcheck = pkgs.writeShellScriptBin "shellcheck" ''
    if [ "$#" -eq 3 ] && [ "$1" = --exclude=SC2016,SC1112 ] && [ "$2" = "$out/activate" ] && [ "$3" = "$out/activate-user" ] \
      && ${pkgs.gnused}/bin/sed -E 's|${storePrefix}|${placeholderPrefix}|g' "$2" | cmp -s - ${checked}; then
      exec ${lib.getExe pkgs.shellcheck} "$1" "$3"
    fi
    exec ${lib.getExe pkgs.shellcheck} "$@"
  '';
in
{
  options.pnixos.reuseActivationCheck = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "Run nix-darwin's shellcheck of the activation script in a derivation of its own, keyed by the script with store hashes replaced, so a rebuild whose script differs only in store paths reuses the result instead of checking the whole script again. The system build compares the script it wrote with the checked one and runs shellcheck as usual when they differ.";
  };

  config = lib.mkIf (config.pnixos.reuseActivationCheck && options.system ? systemBuilderArgs) {
    system.systemBuilderArgs.nativeBuildInputs = [ shellcheck ];
  };
}
