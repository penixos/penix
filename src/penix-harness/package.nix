{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "penix-harness";
  version = "0.1.0";
  src = import ../rust-workspace.nix { inherit lib; };
  cargoLock.lockFile = ../../Cargo.lock;
  buildAndTestSubdir = "src/penix-harness";
  meta = {
    description = "Compares penix against upstream Nix: identical .drv files and benchmark timings";
    license = lib.licenses.lgpl21Plus;
    mainProgram = "penix-harness";
  };
}
