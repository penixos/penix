{
  lib,
  rustPlatform,
  nix-cli,
  penix-evald,
}:
rustPlatform.buildRustPackage {
  pname = "penix-nix";
  version = "0.1.0";
  src = import ../rust-workspace.nix { inherit lib; };
  cargoLock.lockFile = ../../Cargo.lock;
  buildAndTestSubdir = "src/penix-nix";
  env = {
    PENIX_REAL_NIX = "${nix-cli}/bin/nix";
    PENIX_EVALD_SERVER = lib.getExe penix-evald;
  };
  meta = {
    description = "penix's nix command: flake builds and raw evaluations through the resident evaluator, Nix for everything else";
    license = lib.licenses.lgpl21Plus;
    mainProgram = "penix-nix";
  };
}
