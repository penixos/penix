{ lib }:
lib.fileset.toSource {
  root = ../.;
  fileset = lib.fileset.unions [
    ../Cargo.toml
    ../Cargo.lock
    ./penix-harness/Cargo.toml
    ./penix-harness/src
    ./penix-harness/nix
    ./penix-evald/Cargo.toml
    ./penix-evald/build.rs
    ./penix-evald/src
    ./penix-nix/Cargo.toml
    ./penix-nix/src
    ./penix-darwin/Cargo.toml
    ./penix-darwin/src
  ];
}
