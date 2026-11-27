# penix

A faster Nix, and PenixOS: a minimal NixOS that boots into Hyprland with a
terminal running Claude Code.

penix builds Determinate's Nix (`nix-src`, a flake input) with its own patches,
and adds a resident evaluator, `penix-evald`, that keeps an evaluated nixpkgs
package set warm between rebuilds. Every change is checked by an oracle that
compares `.drv` files against upstream Nix across nixpkgs, so the binary cache
stays usable.

```
nix build .#nix                  penix's Nix
nix run .#oracle                 compare .drv files against upstream Nix
nix run .#bench                  benchmark against upstream Nix
nix flake check                  build, test, lint and format checks
```

PenixOS: `lib.penixos.nixosSystem { system; modules; }`, with the modules
`nixosModules.penixos` (all of the below), `penixos-slim`, `penixos-fast` and
`penixos-desktop`.

Decisions and measurements: [doc/design.md](doc/design.md),
[doc/research.md](doc/research.md), [doc/phase1.md](doc/phase1.md),
[doc/harness.md](doc/harness.md).
