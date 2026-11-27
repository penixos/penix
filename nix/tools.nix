{
  lib,
  nixpkgs,
  pkgs,
  nix,
}:
let
  lock = lib.importJSON ../flake.lock;
  lockedNixpkgs = lock.nodes.${lock.nodes.root.inputs.nixpkgs}.locked;

  cLibraries = {
    inherit (nix)
      nix-flake-c
      nix-expr-c
      nix-fetchers-c
      nix-store-c
      nix-util-c
      ;
  };

  penix-harness = pkgs.callPackage ../src/penix-harness/package.nix { };
  penix-evald = pkgs.callPackage ../src/penix-evald/package.nix cLibraries;

  harnessCommand =
    command:
    pkgs.runCommand "penix-${command}" { nativeBuildInputs = [ pkgs.makeBinaryWrapper ]; } ''
      makeBinaryWrapper ${lib.getExe penix-harness} $out/bin/penix-${command} \
        --add-flags ${command} \
        --set-default PENIX_HARNESS_NIXPKGS ${nixpkgs} \
        --set-default PENIX_HARNESS_NIXPKGS_URL ${lockedNixpkgs.url} \
        --set-default PENIX_HARNESS_NIXPKGS_NARHASH ${lockedNixpkgs.narHash} \
        --set-default PENIX_HARNESS_REFERENCE ${pkgs.nixVersions.latest}/bin \
        --set-default PENIX_HARNESS_CANDIDATE ${nix.nix-cli}/bin \
        --prefix PATH : ${lib.makeBinPath [ pkgs.git ]}
    '';

  app = command: description: {
    type = "app";
    program = "${harnessCommand command}/bin/penix-${command}";
    meta.description = description;
  };

  clippy =
    package:
    package.overrideAttrs (old: {
      pname = "${old.pname}-clippy";
      nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.clippy ];
      buildPhase = ''
        runHook preBuild
        cargo clippy --offline --all-targets --package ${old.pname} -- --deny warnings
        runHook postBuild
      '';
      doCheck = false;
      dontFixup = true;
      installPhase = "mkdir $out";
    });
in
{
  inherit penix-harness penix-evald;

  apps = {
    oracle = app "oracle" "Check that penix produces the same .drv files as upstream Nix across nixpkgs and NixOS";
    bench = app "bench" "Time penix against upstream Nix on the benchmark suite";
  };

  checks = {
    inherit penix-harness penix-evald;
    penix-harness-clippy = clippy penix-harness;
    penix-evald-clippy = clippy penix-evald;
    rust-fmt = pkgs.runCommand "penix-rust-fmt" { nativeBuildInputs = [ pkgs.rustfmt ]; } ''
      rustfmt --check --edition 2024 ${../src/penix-harness/src}/main.rs ${../src/penix-evald/src}/main.rs ${../src/penix-evald/src}/bin/penixos-rebuild.rs
      touch $out
    '';
    nix-fmt =
      pkgs.runCommand "penix-nix-fmt"
        {
          nativeBuildInputs = [ pkgs.nixfmt ];
          src = lib.fileset.toSource {
            root = ../.;
            fileset = lib.fileset.fileFilter (file: file.hasExt "nix") ../.;
          };
        }
        ''
          find $src -name '*.nix' -print0 | xargs -0 nixfmt --check
          touch $out
        '';
  };

  devShell = pkgs.mkShell {
    packages = [
      pkgs.cargo
      pkgs.rustc
      pkgs.clippy
      pkgs.rustfmt
      pkgs.pkg-config
      pkgs.nixfmt
    ];
    buildInputs = lib.attrValues cLibraries;
  };
}
