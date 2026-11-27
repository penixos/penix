{
  lib,
  rustPlatform,
  pkg-config,
  nix-flake-c,
  nix-expr-c,
  nix-fetchers-c,
  nix-store-c,
  nix-util-c,
}:
rustPlatform.buildRustPackage {
  pname = "penix-evald";
  version = "0.1.0";
  src = import ../rust-workspace.nix { inherit lib; };
  cargoLock.lockFile = ../../Cargo.lock;
  buildAndTestSubdir = "src/penix-evald";
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [
    nix-flake-c
    nix-expr-c
    nix-fetchers-c
    nix-store-c
    nix-util-c
  ];
  meta = {
    description = "Resident Nix evaluator that keeps a shared nixpkgs package set warm across evaluations";
    license = lib.licenses.lgpl21Plus;
    mainProgram = "penix-evald";
  };
}
