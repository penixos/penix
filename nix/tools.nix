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

  pnix-harness = pkgs.callPackage ../src/pnix-harness/package.nix { };
  pnix-evald = pkgs.callPackage ../src/pnix-evald/package.nix cLibraries;
  pnix-darwin = pkgs.rustPlatform.buildRustPackage {
    pname = "pnix-darwin";
    version = "0.1.0";
    src = import ../src/rust-workspace.nix { inherit lib; };
    cargoLock.lockFile = ../Cargo.lock;
    buildAndTestSubdir = "src/pnix-darwin";
    meta = {
      description = "Helpers that let nix-darwin activation skip work that would change nothing";
      license = lib.licenses.lgpl21Plus;
      mainProgram = "pnix-plist-equal";
    };
  };
  pnix-nix = pkgs.callPackage ../src/pnix-nix/package.nix {
    inherit (nix) nix-cli;
    inherit pnix-evald;
  };
  pnix =
    pkgs.runCommand "pnix-${nix.nix-cli.version}"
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
        ln -s ${lib.getExe pnix-nix} $out/bin/nix
      '';

  harnessCommand =
    command:
    pkgs.runCommand "pnix-${command}" { nativeBuildInputs = [ pkgs.makeBinaryWrapper ]; } ''
      makeBinaryWrapper ${lib.getExe pnix-harness} $out/bin/pnix-${command} \
        --add-flags ${command} \
        --set-default PNIX_HARNESS_NIXPKGS ${nixpkgs} \
        --set-default PNIX_HARNESS_NIXPKGS_URL ${lockedNixpkgs.url} \
        --set-default PNIX_HARNESS_NIXPKGS_NARHASH ${lockedNixpkgs.narHash} \
        --set-default PNIX_HARNESS_REFERENCE ${pkgs.nixVersions.latest}/bin \
        --set-default PNIX_HARNESS_CANDIDATE ${nix.nix-cli}/bin \
        --prefix PATH : ${lib.makeBinPath [ pkgs.git ]}
    '';

  cachePush = pkgs.writeShellApplication {
    name = "pnix-cache-push";
    runtimeInputs = [ nix.nix-cli ];
    text = ''
      if [ $# -lt 1 ]; then
        echo "usage: pnix-cache-push DIRECTORY [INSTALLABLE...]" >&2
        echo "Signs and writes a static binary cache to DIRECTORY; any web server can serve it." >&2
        exit 2
      fi
      mkdir -p "$1"
      destination=$(cd "$1" && pwd)
      shift
      key=''${PNIX_CACHE_KEY:-$HOME/.config/pnix/cache-key.secret}
      if [ ! -r "$key" ]; then
        echo "pnix-cache-push: no signing key at $key" >&2
        echo "create one with: nix key generate-secret --key-name pnix-cache-1 > $key" >&2
        exit 1
      fi
      if [ $# -eq 0 ]; then
        set -- ${
          lib.concatMapStringsSep " " (name: "${self}#packages.${pkgs.stdenv.hostPlatform.system}.${name}") [
            "pnix"
            "pnix-evald"
            "pnix-nix"
          ]
        }
      fi
      nix copy --to "file://$destination?compression=zstd&parallel-compression=true&secret-key=$key" "$@"
      echo "pnix-cache-push: wrote $destination"
    '';
  };

  app = command: description: {
    type = "app";
    program = "${harnessCommand command}/bin/pnix-${command}";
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
    pnix-harness
    pnix-evald
    pnix-nix
    pnix
    pnix-darwin
    ;

  apps = {
    oracle = app "oracle" "Check that pnix produces the same .drv files as upstream Nix across nixpkgs and NixOS";
    bench = app "bench" "Time pnix against upstream Nix on the benchmark suite";
    cache-push = {
      type = "app";
      program = lib.getExe cachePush;
      meta.description = "Sign pnix's packages and write them as a static binary cache directory";
    };
  };

  checks = {
    inherit
      pnix-harness
      pnix-evald
      pnix-nix
      pnix-darwin
      ;
    pnix-nix-clippy = clippy pnix-nix;
    pnix-darwin-clippy = clippy pnix-darwin;
    pnix-harness-clippy = clippy pnix-harness;
    pnix-evald-clippy = clippy pnix-evald;
    rust-fmt = pkgs.runCommand "pnix-rust-fmt" { nativeBuildInputs = [ pkgs.rustfmt ]; } ''
      cd ${import ../src/rust-workspace.nix { inherit lib; }}
      rustfmt --check --edition 2024 src/pnix-harness/src/main.rs src/pnix-evald/src/main.rs src/pnix-evald/src/bin/pnixos-rebuild.rs src/pnix-nix/src/main.rs src/pnix-darwin/src/main.rs
      rustfmt --check --edition 2024 ${../src/pnix-units/main.rs} ${../src/pnix-etc/main.rs}
      touch $out
    '';
    pnix-units-etc-clippy =
      pkgs.runCommandCC "pnix-units-etc-clippy"
        {
          nativeBuildInputs = [
            pkgs.clippy
            pkgs.rustc
          ];
        }
        ''
          clippy-driver --edition 2024 --deny warnings --emit=metadata --out-dir $TMPDIR ${../src/pnix-units/main.rs}
          clippy-driver --edition 2024 --deny warnings --emit=metadata --out-dir $TMPDIR ${../src/pnix-etc/main.rs}
          rustc --edition 2024 --test -o $TMPDIR/pnix-etc-tests ${../src/pnix-etc/main.rs}
          $TMPDIR/pnix-etc-tests
          touch $out
        '';
    nix-fmt =
      pkgs.runCommand "pnix-nix-fmt"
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
