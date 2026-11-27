{
  description = "penix: a faster Nix, and PenixOS built on it";

  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixos-unstable/nixexprs.tar.zst";
    nix-src = {
      url = "github:DeterminateSystems/nix-src";
      inputs.nixpkgs.url = "github:NixOS/nixpkgs/f68407657ad294471eb4b2e65d193df26edf729f";
      inputs.flake-parts.url = "github:hercules-ci/flake-parts";
      inputs.git-hooks-nix.url = "github:cachix/git-hooks.nix";
    };
  };

  outputs = inputs: import ./nix/outputs.nix inputs;
}
