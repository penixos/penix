{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "pnix-harness";
  version = "0.1.0";
  src = import ../rust-workspace.nix { inherit lib; };
  cargoLock.lockFile = ../../Cargo.lock;
  buildAndTestSubdir = "src/pnix-harness";
  meta = {
    description = "Compares pnix against upstream Nix: identical .drv files and benchmark timings";
    license = lib.licenses.lgpl21Plus;
    mainProgram = "pnix-harness";
  };
}
