{
  lib,
  nixpkgs,
  system,
  fast,
}:
let
  pkgs = nixpkgs.legacyPackages.${system};

  etcTree =
    compiled:
    (nixpkgs.lib.nixosSystem {
      modules = [
        fast
        (
          { pkgs, ... }:
          {
            nixpkgs.hostPlatform = system;
            pnixos.compiledEtc = compiled;
            boot.loader.grub.enable = false;
            fileSystems."/" = {
              device = "/dev/null";
              fsType = "ext4";
            };
            system.stateVersion = lib.trivial.release;
            services.openssh.enable = true;
            environment.etc = {
              "secret.conf" = {
                text = "x";
                mode = "0600";
                user = "nobody";
                group = "nogroup";
              };
              "nested/deeper/file".text = "y";
              "with space/and\ttab".text = "z";
              "fonts-glob".source = "${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSans*";
              dup-a = {
                target = "duplicate";
                text = "first";
              };
              dup-b = {
                target = "duplicate";
                text = "second";
              };
            };
          }
        )
      ];
    }).config.system.build.etc;
in
{
  nixos-etc-equivalence = pkgs.runCommand "nixos-etc-equivalence" { } ''
    diff -r --no-dereference ${etcTree false} ${etcTree true}
    touch $out
  '';
}
