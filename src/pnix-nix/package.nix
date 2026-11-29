{
  lib,
  rustPlatform,
  nix-cli,
  pnix-evald,
}:
rustPlatform.buildRustPackage {
  pname = "pnix-nix";
  version = "0.1.0";
  src = import ../rust-workspace.nix { inherit lib; };
  cargoLock.lockFile = ../../Cargo.lock;
  buildAndTestSubdir = "src/pnix-nix";
  env = {
    PNIX_REAL_NIX = "${nix-cli}/bin/nix";
    PNIX_EVALD_SERVER = lib.getExe pnix-evald;
  };
  meta = {
    description = "pnix's nix command: flake builds and raw evaluations through the resident evaluator, Nix for everything else";
    license = lib.licenses.lgpl21Plus;
    mainProgram = "pnix-nix";
  };
}
