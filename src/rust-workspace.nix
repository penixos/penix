{ lib }:
lib.fileset.toSource {
  root = ../.;
  fileset = lib.fileset.unions [
    ../Cargo.toml
    ../Cargo.lock
    ./pnix-harness/Cargo.toml
    ./pnix-harness/src
    ./pnix-harness/nix
    ./pnix-evald/Cargo.toml
    ./pnix-evald/build.rs
    ./pnix-evald/src
    ./pnix-nix/Cargo.toml
    ./pnix-nix/src
    ./pnix-darwin/Cargo.toml
    ./pnix-darwin/src
  ];
}
