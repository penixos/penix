{
  self,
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
  penix-darwin = pkgs.rustPlatform.buildRustPackage {
    pname = "penix-darwin";
    version = "0.1.0";
    src = import ../src/rust-workspace.nix { inherit lib; };
    cargoLock.lockFile = ../Cargo.lock;
    buildAndTestSubdir = "src/penix-darwin";
    meta = {
      description = "Helpers that let nix-darwin activation skip work that would change nothing";
      license = lib.licenses.lgpl21Plus;
      mainProgram = "penix-plist-equal";
    };
  };
  penix-nix = pkgs.callPackage ../src/penix-nix/package.nix {
    inherit (nix) nix-cli;
    inherit penix-evald;
  };
  penix =
    pkgs.runCommand "penix-${nix.nix-cli.version}"
      {
        inherit (nix.nix-cli) pname version;
        passthru = nix.nix-cli.passthru or { };
        meta = (nix.nix-cli.meta or { }) // {
          mainProgram = "nix";
        };
      }
      ''
        mkdir -p $out/bin
        for entry in ${nix.nix-cli}/*; do
          [ "$(basename "$entry")" = bin ] || ln -s "$entry" $out/
        done
        for tool in ${nix.nix-cli}/bin/*; do
          ln -s "$tool" $out/bin/
        done
        rm $out/bin/nix
        ln -s ${lib.getExe penix-nix} $out/bin/nix
      '';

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

  cachePush = pkgs.writeShellApplication {
    name = "penix-cache-push";
    runtimeInputs = [ nix.nix-cli ];
    text = ''
      if [ $# -lt 1 ]; then
        echo "usage: penix-cache-push DIRECTORY [INSTALLABLE...]" >&2
        echo "Signs and writes a static binary cache to DIRECTORY; any web server can serve it." >&2
        exit 2
      fi
      mkdir -p "$1"
      destination=$(cd "$1" && pwd)
      shift
      key=''${PENIX_CACHE_KEY:-$HOME/.config/penix/cache-key.secret}
      if [ ! -r "$key" ]; then
        echo "penix-cache-push: no signing key at $key" >&2
        echo "create one with: nix key generate-secret --key-name penix-cache-1 > $key" >&2
        exit 1
      fi
      if [ $# -eq 0 ]; then
        set -- ${
          lib.concatMapStringsSep " " (name: "${self}#packages.${pkgs.stdenv.hostPlatform.system}.${name}") [
            "penix"
            "penix-evald"
            "penix-nix"
          ]
        }
      fi
      nix copy --to "file://$destination?compression=zstd&parallel-compression=true&secret-key=$key" "$@"
      echo "penix-cache-push: wrote $destination"
    '';
  };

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
  inherit
    penix-harness
    penix-evald
    penix-nix
    penix
    penix-darwin
    ;

  apps = {
    oracle = app "oracle" "Check that penix produces the same .drv files as upstream Nix across nixpkgs and NixOS";
    bench = app "bench" "Time penix against upstream Nix on the benchmark suite";
    cache-push = {
      type = "app";
      program = lib.getExe cachePush;
      meta.description = "Sign penix's packages and write them as a static binary cache directory";
    };
  };

  checks = {
    inherit
      penix-harness
      penix-evald
      penix-nix
      penix-darwin
      ;
    penix-nix-clippy = clippy penix-nix;
    penix-darwin-clippy = clippy penix-darwin;
    penix-harness-clippy = clippy penix-harness;
    penix-evald-clippy = clippy penix-evald;
    rust-fmt = pkgs.runCommand "penix-rust-fmt" { nativeBuildInputs = [ pkgs.rustfmt ]; } ''
      cd ${import ../src/rust-workspace.nix { inherit lib; }}
      rustfmt --check --edition 2024 src/penix-harness/src/main.rs src/penix-evald/src/main.rs src/penix-evald/src/bin/penixos-rebuild.rs src/penix-nix/src/main.rs src/penix-darwin/src/main.rs
      rustfmt --check --edition 2024 ${../src/penix-units/main.rs} ${../src/penix-etc/main.rs}
      touch $out
    '';
    penix-units-clippy =
      pkgs.runCommand "penix-units-clippy"
        {
          nativeBuildInputs = [
            pkgs.clippy
            pkgs.rustc
          ];
        }
        ''
          clippy-driver --edition 2024 --deny warnings --emit=metadata --out-dir $TMPDIR ${../src/penix-units/main.rs}
          clippy-driver --edition 2024 --deny warnings --emit=metadata --out-dir $TMPDIR ${../src/penix-etc/main.rs}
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
